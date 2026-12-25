use chrono::{DateTime, Utc};

use crate::course::CourseId;
use crate::error::{DomainError, DomainResult};
use crate::user::UserId;

/// 一节课 = 一个课时。课件挂在课时上，教师“上课”时选定某个课时。
#[derive(Debug, Clone)]
pub struct Lesson {
    pub id: String,
    pub course_id: CourseId,
    pub title: String,
    pub summary: String,
    pub sort_no: i32,
    pub visible: bool,
    pub created_at: DateTime<Utc>,
}

impl Lesson {
    pub fn validate_title(raw: &str) -> DomainResult<String> {
        let t = raw.trim();
        if t.is_empty() {
            return Err(DomainError::invalid("课时标题不能为空"));
        }
        if t.chars().count() > 120 {
            return Err(DomainError::invalid("课时标题不能超过 120 个字"));
        }
        Ok(t.to_string())
    }
}

/// 课件形态：平台内制作（page）或上传文件（file）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialKind {
    Page,
    File,
}

impl MaterialKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            MaterialKind::Page => "page",
            MaterialKind::File => "file",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "file" => MaterialKind::File,
            _ => MaterialKind::Page,
        }
    }
}

/// 课件条目。
#[derive(Debug, Clone)]
pub struct Material {
    pub id: String,
    pub course_id: CourseId,
    pub lesson_id: Option<String>,
    pub title: String,
    pub kind: MaterialKind,
    /// 页面型课件的 HTML 正文（已做白名单过滤）
    pub content: String,
    /// 学生版正文（已剔除教师专属块）。None 表示未分版本，学生沿用 content
    pub student_content: Option<String>,
    /// 可视化编辑器结构 JSON（只在教师端用于二次编辑，不对外下发 HTML 时忽略）
    pub editor_json: Option<String>,
    pub file_id: Option<String>,
    pub sort_no: i32,
    pub visible: bool,
    pub created_at: DateTime<Utc>,
}

impl Material {
    pub const MAX_CONTENT_BYTES: usize = 2 * 1024 * 1024;

    pub fn validate_title(raw: &str) -> DomainResult<String> {
        let t = raw.trim();
        if t.is_empty() {
            return Err(DomainError::invalid("课件标题不能为空"));
        }
        if t.chars().count() > 160 {
            return Err(DomainError::invalid("课件标题不能超过 160 个字"));
        }
        Ok(t.to_string())
    }

    pub fn check_content(raw: &str) -> DomainResult<()> {
        if raw.len() > Self::MAX_CONTENT_BYTES {
            return Err(DomainError::invalid("课件内容超过 2MB，请拆分到多个页面"));
        }
        Ok(())
    }

    /// 学生能看到的正文：优先学生版
    pub fn student_view_content(&self) -> &str {
        self.student_content.as_deref().unwrap_or(&self.content)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    Live,
    Ended,
}

impl SessionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            SessionStatus::Live => "LIVE",
            SessionStatus::Ended => "ENDED",
        }
    }

    pub fn parse(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("ENDED") {
            SessionStatus::Ended
        } else {
            SessionStatus::Live
        }
    }
}

/// 上课会话：教师开始上课后创建，学生端据此跟随当前课件。
#[derive(Debug, Clone)]
pub struct LiveSession {
    pub id: String,
    pub course_id: CourseId,
    /// 本次上课班级；None 表示兼容旧课程的整门课课堂。
    pub class_id: Option<String>,
    pub lesson_id: Option<String>,
    pub material_id: Option<String>,
    pub teacher_id: UserId,
    pub status: SessionStatus,
    /// 仅教师可调整；关闭后保留学生当前课件，不自动切换到教师下一页。
    pub follow_enabled: bool,
    /// 教师端正在全屏展示课件时为 true，学生端据此自动进入全屏课件视图。
    pub stage_fullscreen: bool,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}
