use std::sync::Arc;

use chrono::Utc;
use domain::course::CourseId;
use domain::error::{DomainError, DomainResult};
use domain::file::{CourseFile, FileKind, RelativePath};
use domain::ports::FileStore;
use domain::repository::{CourseFileRepository, CourseRepository};
use domain::user::{Role, TeacherAccount};

/// 取文件的两种视角。
///
/// 学生端只能拿「可见课程 + 可见课件」；教师端能拿隐藏课件和教案，
/// 但**必须**是该课程的拥有者（管理员例外）。
/// 文件 id 是 UUID，猜不出来，但拿到 id 就能跨教师读 —— 例如学生把某份
/// 可见课件的地址发给另一位老师，那位老师就能顺着 id 读到同课上别人
/// 看不到的教案。所以教师视角不能只验「是不是老师」。
#[derive(Clone, Copy)]
pub enum FileView<'a> {
    Student,
    Staff(&'a TeacherAccount),
}

/// 课件用例：上传、删除、显示/隐藏、取文件内容。
pub struct UploadService {
    courses: Arc<dyn CourseRepository>,
    files: Arc<dyn CourseFileRepository>,
    materials: Arc<dyn domain::repository::MaterialRepository>,
    store: Arc<dyn FileStore>,
    /// 同一教师的上传串行化，确保配额检查与元数据写入之间没有并发超额窗口。
    upload_locks: std::sync::Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

pub struct UploadCommand {
    pub course_id: String,
    pub file_name: String,
    pub bytes: bytes::Bytes,
    /// `material`（普通资料）、`plan`（教案）或 `courseware`（内部课件资源）
    pub category: String,
}

impl UploadService {
    pub fn new(
        courses: Arc<dyn CourseRepository>,
        files: Arc<dyn CourseFileRepository>,
        materials: Arc<dyn domain::repository::MaterialRepository>,
        store: Arc<dyn FileStore>,
    ) -> Self {
        Self {
            courses,
            files,
            materials,
            store,
            upload_locks: Default::default(),
        }
    }

    pub async fn upload(
        &self,
        teacher: &TeacherAccount,
        cmd: UploadCommand,
    ) -> DomainResult<CourseFile> {
        if cmd.bytes.is_empty() {
            return Err(DomainError::invalid("上传的文件是空的"));
        }
        self.upload_validated(
            teacher,
            cmd.course_id,
            cmd.file_name,
            cmd.bytes.len() as i64,
            cmd.category,
            Some(Box::pin(futures_util::stream::once(async move {
                Ok(cmd.bytes)
            }))),
        )
        .await
    }

    /// multipart 主链路：先校验课程归属与配额，再逐块写临时文件，最后发布并登记元数据。
    pub async fn upload_stream(
        &self,
        teacher: &TeacherAccount,
        course_id: String,
        file_name: String,
        size_hint: i64,
        category: String,
        body: futures_util::stream::BoxStream<'_, std::result::Result<bytes::Bytes, DomainError>>,
    ) -> DomainResult<CourseFile> {
        self.upload_validated(
            teacher,
            course_id,
            file_name,
            size_hint,
            category,
            Some(body),
        )
        .await
    }

    async fn upload_validated(
        &self,
        teacher: &TeacherAccount,
        course_id: String,
        file_name: String,
        size_hint: i64,
        category: String,
        body: Option<
            futures_util::stream::BoxStream<'_, std::result::Result<bytes::Bytes, DomainError>>,
        >,
    ) -> DomainResult<CourseFile> {
        if size_hint < 0 || size_hint > CourseFile::max_upload_size() {
            return Err(DomainError::invalid("文件太大（上限 300MB）"));
        }
        let cid = CourseId::new(&course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        // 每教师 2GB 课程文件配额：同一教师串行化，防止并发检查均看到旧用量。
        const TEACHER_STORAGE_QUOTA: i64 = 2 * 1024 * 1024 * 1024;
        let upload_lock = {
            let mut locks = self.upload_locks.lock().unwrap_or_else(|e| e.into_inner());
            locks
                .entry(teacher.id.as_str().to_string())
                .or_default()
                .clone()
        };
        let _upload_guard = upload_lock.lock().await;
        let used = self
            .files
            .total_size_by_teacher(teacher.id.as_str())
            .await?;
        if size_hint > 0 && used + size_hint > TEACHER_STORAGE_QUOTA {
            return Err(DomainError::conflict(
                "教师存储空间已满（上限 2GB），请先删除不再使用的文件",
            ));
        }
        let original_name = CourseFile::safe_name(&file_name)?;
        let category = CourseFile::normalize_category(&category);
        let body = body.ok_or_else(|| DomainError::internal("上传数据缺失"))?;
        let stored = self
            .store
            .put_stream(&teacher.id, &cid, &original_name, body)
            .await?;
        // multipart 可能不带 Content-Length，必须在流真正写完后按实际大小复查配额。
        if stored.size > 0 && used + stored.size > TEACHER_STORAGE_QUOTA {
            // 去重路径可能已被其他记录共享；只有确认无引用时才删除实体。
            if self
                .files
                .count_by_path(stored.relative_path.as_str())
                .await
                .unwrap_or(1)
                == 0
            {
                let _ = self.store.remove(&stored.relative_path).await;
            }
            return Err(DomainError::conflict(
                "教师存储空间已满（上限 2GB），请先删除不再使用的文件",
            ));
        }
        let file = CourseFile {
            id: uuid::Uuid::new_v4().simple().to_string(),
            course_id: cid.clone(),
            kind: FileKind::from_name(&original_name),
            category: category.clone(),
            original_name,
            stored_path: stored.relative_path,
            size: stored.size,
            sha256: Some(stored.sha256),
            compressed: stored.compressed,
            stored_size: if stored.compressed {
                Some(stored.stored_size)
            } else {
                None
            },
            visible: category != "plan",
            created_at: Utc::now(),
        };
        if let Err(e) = self.files.insert(&file).await {
            // 数据库失败要把已落盘的文件清掉，避免孤儿文件（被其他记录复用的不动）
            if self
                .files
                .count_by_path(file.stored_path.as_str())
                .await
                .unwrap_or(0)
                == 0
            {
                let _ = self.store.remove(&file.stored_path.clone()).await;
            }
            return Err(e);
        }
        Ok(file)
    }

    /// 平台内编辑导入的 HTML 章节课件源码：只允许课程所有者修改 `courseware` HTML 文件。
    /// 新内容按普通上传流程落盘并更新元数据，旧物理文件无引用时清理。
    pub async fn update_html_source(
        &self,
        teacher: &TeacherAccount,
        file_id: &str,
        content: String,
    ) -> DomainResult<CourseFile> {
        const MAX_SOURCE_BYTES: usize = 16 * 1024 * 1024;
        if content.trim().is_empty() {
            return Err(DomainError::invalid("课件内容不能为空"));
        }
        if content.len() > MAX_SOURCE_BYTES {
            return Err(DomainError::invalid("HTML 课件源码太大（上限 16MB）"));
        }
        let mut file = self
            .files
            .find(file_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let course = self
            .courses
            .find(&file.course_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        if file.kind != FileKind::Html || file.category != "courseware" {
            return Err(DomainError::invalid("只有 HTML 章节课件支持源码编辑"));
        }
        let old_path = file.stored_path.clone();
        let bytes = bytes::Bytes::from(content.into_bytes());
        let stored = self
            .store
            .put(&teacher.id, &file.course_id, &file.original_name, bytes)
            .await?;
        file.stored_path = stored.relative_path;
        file.size = stored.size;
        file.sha256 = Some(stored.sha256);
        file.compressed = stored.compressed;
        file.stored_size = if stored.compressed {
            Some(stored.stored_size)
        } else {
            None
        };
        if let Err(e) = self.files.update_content(&file).await {
            let _ = self.store.remove(&file.stored_path).await;
            return Err(e);
        }
        if old_path != file.stored_path
            && self
                .files
                .count_by_path(old_path.as_str())
                .await
                .unwrap_or(1)
                == 0
        {
            let _ = self.store.remove(&old_path).await;
        }
        Ok(file)
    }

    pub async fn set_visible(
        &self,
        teacher: &TeacherAccount,
        file_id: &str,
        visible: bool,
    ) -> DomainResult<CourseFile> {
        let file = self
            .files
            .find(file_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let course = self
            .courses
            .find(&file.course_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        if file.category == "plan" && visible {
            return Err(DomainError::invalid(
                "教案和教学设计只给教师看，不能对学生公开",
            ));
        }
        self.files.set_visible(file_id, visible).await?;
        let mut file = file;
        file.visible = visible;
        Ok(file)
    }

    pub async fn delete(&self, teacher: &TeacherAccount, file_id: &str) -> DomainResult<()> {
        let file = self
            .files
            .find(file_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let course = self
            .courses
            .find(&file.course_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        self.files.delete(file_id).await?;
        // 同一份物理文件可能被多条记录复用（去重），最后一个引用删掉后才真正删盘
        if self.files.count_by_path(file.stored_path.as_str()).await? == 0 {
            self.store.remove(&file.stored_path).await?;
        }
        Ok(())
    }

    /// 取文件：按视角校验可见性 / 归属。
    pub async fn content(
        &self,
        file_id: &str,
        view: FileView<'_>,
    ) -> DomainResult<(CourseFile, Vec<u8>)> {
        let file = self.checked(file_id, view).await?;
        let bytes = self.store.read(&file.stored_path).await?;
        Ok((file, bytes))
    }

    /// 取文件（流式用）：能直接从磁盘读的返回路径，需要解压的返回 None。
    /// 5000 人同时下 50MB 课件时，整读进内存会直接 OOM，必须走这条路。
    pub async fn content_stream(
        &self,
        file_id: &str,
        view: FileView<'_>,
    ) -> DomainResult<(CourseFile, Option<std::path::PathBuf>)> {
        let file = self.checked(file_id, view).await?;
        let path = self.store.local_file(&file.stored_path);
        Ok((file, path))
    }

    /// 文件存在 + 权限校验：
    /// - 学生视角：课件可见 + 课程可见；
    /// - 教师视角：课程归属本人（管理员放行）。教案（`plan`）只走这条。
    async fn checked(&self, file_id: &str, view: FileView<'_>) -> DomainResult<CourseFile> {
        let file = self
            .files
            .find(file_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let course = self
            .courses
            .find(&file.course_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        match view {
            FileView::Student => {
                if file.category == "courseware" {
                    // 内部资源不进资料列表，但必须能作为可见章节课件的 iframe 内容加载。
                    // 仅当它仍被本课程的可见 page 课件引用，且引用条目和文件都可见时才放行。
                    let linked = self
                        .materials
                        .list_by_course(&file.course_id, true)
                        .await?
                        .into_iter()
                        .any(|m| {
                            m.kind == domain::lesson::MaterialKind::Page
                                && m.file_id.as_deref() == Some(file.id.as_str())
                        });
                    if !linked || !file.visible || !course.visible {
                        return Err(DomainError::NotFound);
                    }
                } else if !file.visible || !course.visible {
                    return Err(DomainError::NotFound);
                }
            }
            FileView::Staff(account) => {
                if !course.is_owned_by(&account.id) && account.role != Role::Admin {
                    return Err(DomainError::Forbidden);
                }
            }
        }
        Ok(file)
    }

    pub fn path_of(file: &CourseFile) -> &RelativePath {
        &file.stored_path
    }

    /// 取文件元信息（课件条目拼预览地址用）
    pub async fn find_file(&self, file_id: &str) -> DomainResult<Option<CourseFile>> {
        self.files.find(file_id).await
    }

    /// 按 ID 批量读取文件元信息，供课件列表消除 N+1 查询。
    pub async fn find_files(&self, ids: &[String]) -> DomainResult<Vec<CourseFile>> {
        self.files.find_by_ids(ids).await
    }

    /// 一次取回某课程的文件元信息：列表接口据此批量拼预览地址，避免逐条查库
    pub async fn list_files(&self, course_id: &str) -> DomainResult<Vec<CourseFile>> {
        let cid = CourseId::new(course_id)?;
        self.files.list_by_course(&cid, false).await
    }
}
