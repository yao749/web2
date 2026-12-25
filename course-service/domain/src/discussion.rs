use chrono::{DateTime, Utc};

use crate::course::CourseId;
use crate::error::{DomainError, DomainResult};

/// 讨论区一条发言：学生自报学号/姓名，课程维度共享。
///
/// 从“错题提问”来的发言会带上题目上下文（课件、题号、题干、学生自己的答案），
/// 教师端不必再追问“你说的哪一题”。
#[derive(Debug, Clone)]
pub struct DiscussionMessage {
    pub id: i64,
    pub course_id: CourseId,
    pub student_key: String,
    pub student_name: String,
    pub body: String,
    pub material_id: Option<String>,
    pub question_id: Option<String>,
    pub question_text: Option<String>,
    pub student_answer: Option<String>,
    /// 教师回复指向的那条发言 id；普通发言 / 学生发言为空。
    /// 有了它，学生端能把“老师在答哪一条”显示出来，而不是一律挂在列表末尾。
    pub reply_to: Option<i64>,
    /// 教师发言（学生端显示“老师”徽标，教师回复不受讨论区开关限制）
    pub is_teacher: bool,
    pub created_at: DateTime<Utc>,
}

/// 学生选中某道题提问时携带的上下文（全部可选：普通发言就是全空）。
#[derive(Debug, Clone, Default)]
pub struct QuestionRef {
    pub material_id: Option<String>,
    pub question_id: Option<String>,
    pub question_text: Option<String>,
    pub student_answer: Option<String>,
}

impl QuestionRef {
    pub fn is_empty(&self) -> bool {
        self.material_id.is_none()
            && self.question_id.is_none()
            && self.question_text.is_none()
            && self.student_answer.is_none()
    }

    /// 只保留非空项并校验长度；全空即视为普通发言。
    pub fn clean(self) -> DomainResult<Self> {
        fn take(raw: Option<String>, max: usize, what: &str) -> DomainResult<Option<String>> {
            let t = raw.unwrap_or_default().trim().to_string();
            if t.is_empty() {
                return Ok(None);
            }
            if t.chars().count() > max {
                return Err(DomainError::invalid(format!("{what}不能超过 {max} 个字")));
            }
            Ok(Some(t))
        }
        Ok(Self {
            material_id: take(self.material_id, DiscussionMessage::MAX_ID, "课件编号")?,
            question_id: take(self.question_id, DiscussionMessage::MAX_ID, "题号")?,
            question_text: take(
                self.question_text,
                DiscussionMessage::MAX_QUESTION_TEXT,
                "题干",
            )?,
            student_answer: take(
                self.student_answer,
                DiscussionMessage::MAX_ANSWER,
                "你的答案",
            )?,
        })
    }
}

impl DiscussionMessage {
    pub const MAX_BODY_CHARS: usize = 600;
    pub const MAX_STUDENT_KEY: usize = 64;
    pub const MAX_STUDENT_NAME: usize = 60;
    pub const MAX_ID: usize = 64;
    pub const MAX_QUESTION_TEXT: usize = 300;
    pub const MAX_ANSWER: usize = 200;

    /// 只点了“就这题提问”、没写正文时的默认文案。
    pub const ASK_DEFAULT: &'static str = "这道题我没做对，想请老师讲讲。";

    pub fn validate_body(raw: &str) -> DomainResult<String> {
        let t = raw.trim();
        if t.is_empty() {
            return Err(DomainError::invalid("发言不能为空"));
        }
        if t.chars().count() > Self::MAX_BODY_CHARS {
            return Err(DomainError::invalid(format!(
                "一次发言不能超过 {} 个字",
                Self::MAX_BODY_CHARS
            )));
        }
        Ok(t.to_string())
    }

    pub fn normalize_key(raw: &str) -> String {
        raw.trim().to_lowercase()
    }
}
