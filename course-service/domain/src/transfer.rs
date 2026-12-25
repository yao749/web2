//! 课程转让：教师发起、管理员审批，批准后才变更课程归属。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::{DomainError, DomainResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferStatus {
    Pending,
    Approved,
    Rejected,
}

impl TransferStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            TransferStatus::Pending => "PENDING",
            TransferStatus::Approved => "APPROVED",
            TransferStatus::Rejected => "REJECTED",
        }
    }
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s {
            "PENDING" => Ok(TransferStatus::Pending),
            "APPROVED" => Ok(TransferStatus::Approved),
            "REJECTED" => Ok(TransferStatus::Rejected),
            _ => Err(DomainError::invalid("未知的转让状态")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CourseTransfer {
    pub id: String,
    pub course_id: String,
    pub course_title: String,
    pub from_teacher: String,
    pub from_name: String,
    pub to_teacher: String,
    pub to_name: String,
    pub status: TransferStatus,
    pub note: String,
    pub review_note: String,
    pub reviewed_by: Option<String>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}
