//! OJ 显式映射用例：校验输入边界并编排领域仓储端口。
use std::sync::Arc;

use domain::{
    error::{DomainError, DomainResult},
    oj_mapping::{CourseClassList, MappingState, OjClassPage, OjUserPage, SyncPreview},
    oj_mapping_port::OjMappingRepository,
};

pub struct OjMappingService {
    repository: Arc<dyn OjMappingRepository>,
}

impl OjMappingService {
    pub fn new(repository: Arc<dyn OjMappingRepository>) -> Self {
        Self { repository }
    }

    pub async fn state(&self, course_class_id: &str) -> DomainResult<MappingState> {
        self.validate_course_class_id(course_class_id)?;
        self.repository.state(course_class_id).await
    }
    pub async fn course_classes(&self) -> DomainResult<CourseClassList> {
        self.repository.course_classes().await
    }
    pub async fn oj_users(&self, keyword: &str, offset: i64) -> DomainResult<OjUserPage> {
        self.validate_page(keyword, offset)?;
        self.repository.oj_users(keyword, offset).await
    }
    pub async fn oj_classes(&self, keyword: &str, offset: i64) -> DomainResult<OjClassPage> {
        self.validate_page(keyword, offset)?;
        self.repository.oj_classes(keyword, offset).await
    }
    pub async fn map_student(
        &self,
        roster_student_id: i64,
        oj_user_id: Option<&str>,
        actor: &str,
    ) -> DomainResult<()> {
        if roster_student_id <= 0 {
            return Err(DomainError::invalid("名册学生编号无效"));
        }
        if actor.trim().is_empty() {
            return Err(DomainError::invalid("审计操作者不能为空"));
        }
        if let Some(id) = oj_user_id {
            let id = id.trim();
            if id.is_empty()
                || id.len() > 32
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            {
                return Err(DomainError::invalid("OJ 用户编号格式无效"));
            }
            return self
                .repository
                .map_student(roster_student_id, Some(id), actor)
                .await;
        }
        self.repository
            .map_student(roster_student_id, None, actor)
            .await
    }
    pub async fn map_class(
        &self,
        course_class_id: &str,
        oj_class_id: Option<i64>,
        actor: &str,
    ) -> DomainResult<()> {
        if course_class_id.trim().is_empty() || course_class_id.len() > 32 {
            return Err(DomainError::invalid("课程班级编号无效"));
        }
        if oj_class_id.is_some_and(|id| id <= 0) {
            return Err(DomainError::invalid("OJ 班级编号无效"));
        }
        if actor.trim().is_empty() {
            return Err(DomainError::invalid("审计操作者不能为空"));
        }
        self.repository
            .map_class(course_class_id, oj_class_id, actor)
            .await
    }
    pub async fn preview(&self, course_class_id: &str) -> DomainResult<SyncPreview> {
        self.validate_course_class_id(course_class_id)?;
        self.repository.preview(course_class_id).await
    }
    pub async fn sync(
        &self,
        course_class_id: &str,
        fingerprint: &str,
        actor: &str,
    ) -> DomainResult<SyncPreview> {
        self.validate_course_class_id(course_class_id)?;
        if fingerprint.len() != 64 || !fingerprint.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(DomainError::invalid("同步预览指纹格式无效，请重新预览"));
        }
        if actor.trim().is_empty() {
            return Err(DomainError::invalid("审计操作者不能为空"));
        }
        // 旧 OJ 已退役，禁止再写 class_student/platform_synced_member。
        Err(DomainError::invalid(
            "旧 OJ 已退役，不再支持名册同步；请使用平台原生课程与练习",
        ))
    }

    fn validate_course_class_id(&self, id: &str) -> DomainResult<()> {
        if id.trim().is_empty() || id.len() > 32 {
            return Err(DomainError::invalid("课程班级编号无效"));
        }
        Ok(())
    }

    fn validate_page(&self, keyword: &str, offset: i64) -> DomainResult<()> {
        if keyword.len() > 128 || !(0..=1_000_000).contains(&offset) {
            return Err(DomainError::invalid("候选项查询参数无效"));
        }
        Ok(())
    }
}
