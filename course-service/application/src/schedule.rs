//! 教师课表用例：Excel/图片上传、解析结果保存、手动补时间、读取原文件。

use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use domain::error::{DomainError, DomainResult};
use domain::file::RelativePath;
use domain::ports::{FileStore, TimetableParser};
use domain::repository::ScheduleRepository;
use domain::schedule::{ScheduleEntry, TeacherSchedule};
use domain::user::TeacherAccount;

pub struct ScheduleService {
    schedules: Arc<dyn ScheduleRepository>,
    store: Arc<dyn FileStore>,
    parser: Arc<dyn TimetableParser>,
}

pub struct ScheduleUpload {
    pub file_name: String,
    pub bytes: bytes::Bytes,
    /// 可选的课表标题；不传则用文件名（去扩展名）
    pub title: Option<String>,
}

impl ScheduleService {
    pub fn new(
        schedules: Arc<dyn ScheduleRepository>,
        store: Arc<dyn FileStore>,
        parser: Arc<dyn TimetableParser>,
    ) -> Self {
        Self {
            schedules,
            store,
            parser,
        }
    }

    pub async fn get(&self, teacher: &TeacherAccount) -> DomainResult<Option<TeacherSchedule>> {
        self.schedules.find_by_teacher(teacher.id.as_str()).await
    }

    /// 上传新课表：Excel 解析成节次；图片保存原图，节次留空由教师手动补。
    pub async fn upload(
        &self,
        teacher: &TeacherAccount,
        cmd: ScheduleUpload,
    ) -> DomainResult<TeacherSchedule> {
        if cmd.bytes.is_empty() {
            return Err(DomainError::invalid("上传的课表文件是空的"));
        }
        if cmd.bytes.len() as i64 > TeacherSchedule::MAX_FILE_BYTES {
            return Err(DomainError::invalid("课表文件太大（上限 20MB）"));
        }
        let kind = source_kind(&cmd.file_name)?;
        let entries = if kind == "excel" {
            self.parser.parse_timetable(&cmd.file_name, &cmd.bytes)?
        } else {
            Vec::new()
        };
        let title = cmd
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| title_from_file(&cmd.file_name));
        if title.chars().count() > 60 {
            return Err(DomainError::invalid("课表标题不能超过 60 个字"));
        }
        let old = self.get(teacher).await?;
        let mut schedule = TeacherSchedule {
            teacher_id: teacher.id.as_str().to_string(),
            title,
            source_kind: kind,
            original_name: cmd.file_name,
            stored_path: String::new(),
            size: 0,
            entries,
            remind_minutes: old.as_ref().map(|s| s.remind_minutes).unwrap_or(15),
            updated_at: Utc::now(),
        };
        schedule.entries = schedule.normalized_entries()?;
        schedule.validate()?;
        let stored = self
            .store
            .put_teacher_asset(
                &teacher.id,
                "schedule",
                &schedule.original_name,
                cmd.bytes.clone(),
            )
            .await?;
        schedule.stored_path = stored.relative_path.as_str().to_string();
        schedule.size = cmd.bytes.len() as i64;
        if let Err(e) = self.schedules.save(&schedule).await {
            if old
                .as_ref()
                .map(|o| o.stored_path != schedule.stored_path)
                .unwrap_or(true)
            {
                let _ = self.store.remove(&stored.relative_path).await;
            }
            return Err(e);
        }
        if let Some(old) = old {
            if old.has_file() && old.stored_path != schedule.stored_path {
                if let Ok(rel) = RelativePath::new(&old.stored_path) {
                    let _ = self.store.remove(&rel).await;
                }
            }
        }
        Ok(schedule)
    }

    /// 手动保存课表节次/提醒设置；没有上传文件时也能保存（source_kind=manual）。
    pub async fn save_entries(
        &self,
        teacher: &TeacherAccount,
        title: Option<String>,
        entries: Vec<ScheduleEntry>,
        remind_minutes: i32,
    ) -> DomainResult<TeacherSchedule> {
        let old = self.get(teacher).await?;
        let title = title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .or_else(|| old.as_ref().map(|s| s.title.clone()))
            .unwrap_or_else(|| "我的课表".to_string());
        if title.chars().count() > 60 {
            return Err(DomainError::invalid("课表标题不能超过 60 个字"));
        }
        let mut schedule = if let Some(old) = old {
            old
        } else {
            TeacherSchedule {
                teacher_id: teacher.id.as_str().to_string(),
                title: "我的课表".to_string(),
                source_kind: "manual".to_string(),
                original_name: String::new(),
                stored_path: String::new(),
                size: 0,
                entries: Vec::new(),
                remind_minutes: 15,
                updated_at: Utc::now(),
            }
        };
        schedule.title = title;
        schedule.entries = entries;
        schedule.remind_minutes = remind_minutes;
        schedule.updated_at = Utc::now();
        let normalized = schedule.normalized_entries()?;
        schedule.entries = normalized;
        schedule.validate()?;
        self.schedules.save(&schedule).await?;
        Ok(schedule)
    }

    pub async fn delete(&self, teacher: &TeacherAccount) -> DomainResult<()> {
        let old = self.get(teacher).await?;
        self.schedules.delete(teacher.id.as_str()).await?;
        if let Some(s) = old {
            if s.has_file() {
                if let Ok(rel) = RelativePath::new(&s.stored_path) {
                    let _ = self.store.remove(&rel).await;
                }
            }
        }
        Ok(())
    }

    /// 读取课表原文件（图片预览 / Excel 下载）。
    pub async fn content(
        &self,
        teacher: &TeacherAccount,
    ) -> DomainResult<(TeacherSchedule, Vec<u8>)> {
        let schedule = self.get(teacher).await?.ok_or(DomainError::NotFound)?;
        if !schedule.has_file() {
            return Err(DomainError::NotFound);
        }
        let bytes = self
            .store
            .read(&RelativePath::new(&schedule.stored_path)?)
            .await?;
        Ok((schedule, bytes))
    }
}

fn source_kind(file_name: &str) -> DomainResult<String> {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "xlsx" | "xls" | "xlsm" => Ok("excel".to_string()),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => Ok("image".to_string()),
        _ => Err(DomainError::invalid(
            "课表只支持 Excel（.xlsx/.xls）或图片（png/jpg/jpeg/webp）",
        )),
    }
}

fn title_from_file(file_name: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("我的课表")
        .trim();
    if stem.is_empty() {
        "我的课表".to_string()
    } else {
        stem.chars().take(60).collect()
    }
}
