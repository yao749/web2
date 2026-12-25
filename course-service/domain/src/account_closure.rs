use chrono::{DateTime, Utc};
use serde::Serialize;

/// 教师主动提交的注销申请；管理员可直接注销，无需等待申请。
#[derive(Debug, Clone, Serialize)]
pub struct AccountClosureRequest {
    pub id: u64,
    pub user_id: String,
    pub real_name: String,
    pub reason: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub review_note: Option<String>,
}

/// 数据库已提交、仍待删除的物理文件；删除失败可持久化重试。
#[derive(Debug, Clone, Serialize)]
pub struct PendingFileCleanup {
    pub id: u64,
    pub user_id: String,
    pub path: String,
}

/// 注销确认页的私有资料统计；学校共享班级/学生名册不在清理范围。
#[derive(Debug, Clone, Default, Serialize)]
pub struct AccountDataSummary {
    pub courses: i64,
    pub course_files: i64,
    pub exams: i64,
    pub programming_problems: i64,
    pub certificates: i64,
    pub schedules: i64,
    pub suggestions: i64,
    pub active_sessions: i64,
    pub files_to_delete: Vec<String>,
}
