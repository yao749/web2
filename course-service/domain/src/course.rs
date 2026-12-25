use chrono::{DateTime, Utc};

use crate::error::{DomainError, DomainResult};
use crate::user::UserId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourseId(String);

impl CourseId {
    pub fn new(raw: &str) -> DomainResult<Self> {
        let s = raw.trim();
        if s.is_empty() || s.len() > 32 {
            return Err(DomainError::invalid("课程编号不合法"));
        }
        if !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(DomainError::invalid("课程编号只能包含字母、数字、- 和 _"));
        }
        Ok(CourseId(s.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for CourseId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// 课程用量统计：列表页展示"课时/学生/最近上课"用，按课程聚合。
#[derive(Debug, Clone, Default)]
pub struct CourseStat {
    pub lesson_count: i32,
    pub student_count: i32,
    /// 挂在这门课下的教学班数量（学习通式课程可带多个班）
    pub class_count: i32,
    pub last_live_at: Option<DateTime<Utc>>,
}

/// 课程实体：一个教师开设的一门课，挂若干课件。
#[derive(Debug, Clone)]
pub struct Course {
    pub id: CourseId,
    pub teacher_id: UserId,
    pub title: String,
    /// 科目：数学、物理、信息技术……一位老师可以带多门不同科目的课
    pub subject: String,
    pub subtitle: String,
    pub description: String,
    /// 互动课堂地址（可选），例如 http://教师机:8000/student
    pub interactive_url: Option<String>,
    pub visible: bool,
    /// 讨论区是否对学生开放（默认关闭，由教师在课程页开关）
    pub discussion_open: bool,
    pub created_at: DateTime<Utc>,
}

impl Course {
    pub fn create(
        id: CourseId,
        teacher_id: UserId,
        title: &str,
        subtitle: &str,
        description: &str,
        interactive_url: Option<&str>,
        subject: &str,
    ) -> DomainResult<Self> {
        let title = title.trim();
        if title.is_empty() {
            return Err(DomainError::invalid("课程标题不能为空"));
        }
        if title.chars().count() > 60 {
            return Err(DomainError::invalid("课程标题不能超过 60 个字"));
        }
        let subtitle = subtitle.trim();
        if subtitle.chars().count() > 80 {
            return Err(DomainError::invalid("副标题不能超过 80 个字"));
        }
        let description = description.trim();
        if description.chars().count() > 500 {
            return Err(DomainError::invalid("简介不能超过 500 个字"));
        }
        let interactive_url = match interactive_url {
            Some(u) if !u.trim().is_empty() => {
                let u = u.trim();
                if !(u.starts_with("http://") || u.starts_with("https://")) {
                    return Err(DomainError::invalid(
                        "互动地址必须以 http:// 或 https:// 开头",
                    ));
                }
                Some(u.to_string())
            }
            _ => None,
        };
        let subject = Self::normalize_subject(subject)?;
        Ok(Course {
            id,
            teacher_id,
            title: title.to_string(),
            subject,
            subtitle: subtitle.to_string(),
            description: description.to_string(),
            interactive_url,
            visible: true,
            discussion_open: false,
            created_at: Utc::now(),
        })
    }

    pub fn is_owned_by(&self, who: &UserId) -> bool {
        &self.teacher_id == who
    }

    pub fn rename(&mut self, title: &str, subtitle: &str) -> DomainResult<()> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 60 {
            return Err(DomainError::invalid("课程标题需为 1~60 个字"));
        }
        self.title = title.to_string();
        self.subtitle = subtitle.trim().chars().take(80).collect();
        Ok(())
    }

    /// 科目归一化：留空按“其他”处理，最长 20 字。
    pub fn normalize_subject(subject: &str) -> DomainResult<String> {
        let s = subject.trim();
        if s.is_empty() {
            return Ok("其他".to_string());
        }
        if s.chars().count() > 20 {
            return Err(DomainError::invalid("科目不能超过 20 个字"));
        }
        Ok(s.to_string())
    }

    pub fn set_subject(&mut self, subject: &str) -> DomainResult<()> {
        self.subject = Self::normalize_subject(subject)?;
        Ok(())
    }
}
