//! 班级实体：一年有效期，到期自动解绑学生。
//! owner_id 区分科任老师班级与管理员全校班级；两者生命周期一致。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::{DomainError, DomainResult};

/// 班级存活时长：一年。
pub const CLASS_LIFETIME_DAYS: i64 = 365;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClassStatus {
    Active,
    Expired,
}

impl ClassStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ClassStatus::Active => "active",
            ClassStatus::Expired => "expired",
        }
    }
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s {
            "active" => Ok(ClassStatus::Active),
            "expired" => Ok(ClassStatus::Expired),
            _ => Err(DomainError::invalid("未知的班级状态")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchoolClass {
    pub id: String,
    pub class_name: String,
    /// homeroom=行政班；interest=兴趣班/社团。存量班级默认 homeroom。
    pub class_type: String,
    pub enrollment_year: i32,
    /// 科任老师ID；None = 管理员全校班级
    pub owner_id: Option<String>,
    /// 班主任 user_id；None = 未指定；一班一人，班主任身份只由该字段推导
    pub head_teacher_id: Option<String>,
    /// 班主任姓名（列表展示用，来自 user.real_name 联查）
    pub head_teacher_name: Option<String>,
    /// 学校租户键；None 为历史班级，不能与新学校班级混用。
    pub school_id: Option<String>,
    pub status: ClassStatus,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub expired_at: Option<DateTime<Utc>>,
    /// 当前绑定学生数（列表展示用）
    pub student_count: i64,
}

impl SchoolClass {
    pub fn is_expired(&self) -> bool {
        self.status == ClassStatus::Expired
    }

    pub fn is_head_teacher(&self, user_id: &str) -> bool {
        self.head_teacher_id.as_deref() == Some(user_id)
    }
}

/// 可被指派为班主任的本校教师简要信息（下拉选择用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeacherBrief {
    pub user_id: String,
    pub real_name: String,
}
