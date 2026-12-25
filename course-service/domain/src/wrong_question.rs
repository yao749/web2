//! 错题本领域：课件/考试判错自动入本 + 学生自主录入共用一本；
//! 学生只能“移除”（status=removed），不物理删除，自录条目标 source=manual。

use chrono::{DateTime, Utc};

pub const SOURCE_DECK: &str = "deck";
pub const SOURCE_EXAM: &str = "exam";
pub const SOURCE_MANUAL: &str = "manual";

pub const STATUS_ACTIVE: &str = "active";
pub const STATUS_REMOVED: &str = "removed";

pub const MAX_STEM_CHARS: usize = 8000;
pub const MAX_OPTION_CHARS: usize = 500;
pub const MAX_ANSWER_CHARS: usize = 4000;
pub const MAX_EXPLANATION_CHARS: usize = 4000;
pub const MAX_MANUAL_OPTIONS: usize = 8;

/// 错题本一条记录（数据库行）。
#[derive(Debug, Clone)]
pub struct WrongQuestion {
    pub id: i64,
    pub student_key: String,
    pub student_name: String,
    pub course_id: Option<String>,
    pub source: String,
    pub source_id: String,
    pub question_id: String,
    pub q_type: String,
    pub stem: String,
    pub options_json: Option<String>,
    pub correct_answer: String,
    pub explanation: Option<String>,
    pub my_answer: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

/// 待入本的一行（自动判错或学生自录，id 由数据库生成）。
#[derive(Debug, Clone)]
pub struct NewWrongQuestion {
    pub student_key: String,
    pub student_name: String,
    pub course_id: Option<String>,
    pub source: String,
    pub source_id: String,
    pub question_id: String,
    pub q_type: String,
    pub stem: String,
    pub options_json: Option<String>,
    pub correct_answer: String,
    pub explanation: Option<String>,
    pub my_answer: String,
}
