//! 考试领域：考试定义、学生提交、状态与校验规则。
//! 题目结构复用课件的 DeckDoc（single/multi/fill/qa），判分也复用同一套规则。
use chrono::{DateTime, Utc};

use crate::error::{DomainError, DomainResult};

/// 考试状态：草稿（学生不可见）/ 开放（可考）/ 关闭（停止新考）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExamStatus {
    Draft,
    Open,
    Closed,
}

impl ExamStatus {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "open" => ExamStatus::Open,
            "closed" => ExamStatus::Closed,
            _ => ExamStatus::Draft,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            ExamStatus::Draft => "draft",
            ExamStatus::Open => "open",
            ExamStatus::Closed => "closed",
        }
    }
}

/// 一场考试。
#[derive(Debug, Clone)]
pub struct Exam {
    pub id: String,
    pub course_id: String,
    pub title: String,
    /// 考试时长（分钟），学生开考后倒计时以此计算
    pub duration_min: u32,
    pub status: ExamStatus,
    /// 题目结构 JSON（DeckDoc）
    pub doc_json: String,
    /// 来源试卷文件 id（上传识别出题时记录）
    pub paper_file_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: Option<DateTime<Utc>>,
}

impl Exam {
    pub const MAX_TITLE: usize = 120;
    pub const MIN_DURATION: u32 = 1;
    pub const MAX_DURATION: u32 = 240;
    pub const MAX_DOC_CHARS: usize = 200_000;

    pub fn validate_title(raw: &str) -> DomainResult<String> {
        let t = raw.trim();
        if t.is_empty() || t.chars().count() > Self::MAX_TITLE {
            return Err(DomainError::invalid("请填写 1~120 字的考试名称"));
        }
        Ok(t.to_string())
    }

    pub fn validate_duration(min: u32) -> DomainResult<u32> {
        if !(Self::MIN_DURATION..=Self::MAX_DURATION).contains(&min) {
            return Err(DomainError::invalid("考试时长需在 1~240 分钟之间"));
        }
        Ok(min)
    }

    pub fn validate_doc(raw: &str) -> DomainResult<()> {
        if raw.trim().is_empty() || raw.chars().count() > Self::MAX_DOC_CHARS {
            return Err(DomainError::invalid("题目内容为空或过长"));
        }
        Ok(())
    }

    /// 学生当前能否开考：仅开放状态。
    pub fn accepts_students(&self) -> bool {
        self.status == ExamStatus::Open
    }
}

/// 一名学生的一次考试提交（一人一场只保留一次，重复开考视为续考）。
#[derive(Debug, Clone)]
pub struct ExamSubmission {
    pub id: String,
    pub exam_id: String,
    pub student_key: String,
    pub student_name: String,
    pub started_at: DateTime<Utc>,
    pub submitted_at: Option<DateTime<Utc>>,
    /// 正式作答 JSON：[{qid, value}]，只有交卷时才写入
    pub answers_json: String,
    /// 作答草稿 JSON：[{qid, value}]，学生每次改动后由服务端保存
    pub draft_answers_json: String,
    /// 草稿最后保存时间；为 None 表示还没写过草稿
    pub draft_saved_at: Option<DateTime<Utc>>,
    /// 草稿版本号，用于拒绝乱序到达的旧请求
    pub draft_version: i64,
    pub score: i32,
    pub total: i32,
    pub late: bool,
    /// 是否由服务端在截止时间后自动交卷
    pub auto_submitted: bool,
}

impl ExamSubmission {
    /// 服务端权威截止时间 = 开考时间 + 时长。
    pub fn ends_at(&self, duration_min: u32) -> DateTime<Utc> {
        self.started_at + chrono::Duration::minutes(duration_min as i64)
    }
    pub fn is_submitted(&self) -> bool {
        self.submitted_at.is_some()
    }
}

/// 交卷判分产生的逐题结果（写入 exam_question_result，并作为考试错题入本的来源）。
#[derive(Debug, Clone)]
pub struct ExamQuestionResult {
    pub question_id: String,
    pub q_type: String,
    /// 学生提交的原始作答；未作答为空串
    pub answer: String,
    pub correct: bool,
}
