//! 全校学生名册与 Excel 导入审批的领域对象。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::{DomainError, DomainResult};

/// Excel 里解析出的一行学生（尚未入库）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudentRow {
    pub student_no: String,
    pub student_name: String,
    pub enrollment_year: i32,
    pub class_name: String,
    /// 管理员直接导入时必填；学校小管理员导入可留空，由服务端覆盖为本校。
    #[serde(default)]
    pub school: String,
}

impl StudentRow {
    /// 清洗 + 校验一行。row_no 从 1 开始（不含表头），用于报错定位。
    pub fn normalize(mut self, row_no: usize) -> DomainResult<Self> {
        self.student_no = self.student_no.trim().to_string();
        self.student_name = self.student_name.trim().to_string();
        self.class_name = self.class_name.trim().to_string();
        self.school = self.school.trim().to_string();
        if self.student_no.is_empty() || self.student_no.chars().count() > 32 {
            return Err(DomainError::invalid(format!(
                "第 {row_no} 行：学号为空或超过 32 字符"
            )));
        }
        if !(1900..=2100).contains(&self.enrollment_year) {
            return Err(DomainError::invalid(format!(
                "第 {row_no} 行：入学年份「{}」不是 1900-2100 的年份",
                self.enrollment_year
            )));
        }
        if self.class_name.is_empty() || self.class_name.chars().count() > 100 {
            return Err(DomainError::invalid(format!(
                "第 {row_no} 行：班级为空或超过 100 字符"
            )));
        }
        if self.student_name.chars().count() > 60 {
            return Err(DomainError::invalid(format!(
                "第 {row_no} 行：姓名超过 60 字符"
            )));
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_import_rows_without_school_still_deserialize() {
        let row: StudentRow = serde_json::from_str(
            r#"{"student_no":"20240101","student_name":"张三","enrollment_year":2024,"class_name":"计算机2401"}"#,
        )
        .unwrap();
        assert_eq!(row.school, "");
        assert_eq!(row.normalize(1).unwrap().student_no, "20240101");
    }

    #[test]
    fn school_column_is_trimmed_and_optional() {
        let row = StudentRow {
            student_no: " 20240101 ".into(),
            student_name: " 张三 ".into(),
            enrollment_year: 2024,
            class_name: " 计算机2401 ".into(),
            school: " 广东中学 ".into(),
        }
        .normalize(1)
        .unwrap();
        assert_eq!(row.school, "广东中学");
        assert_eq!(row.student_no, "20240101");
    }
}

/// 已入库的学生。
#[derive(Debug, Clone)]
pub struct Student {
    pub id: i64,
    pub row: StudentRow,
    pub class_id: Option<String>,
    /// 学校租户键。None 仅用于迁移前的历史数据，不能跨学校复用。
    pub school_id: Option<String>,
    /// 当前所在届别；None 表示与 enrollment_year 相同（尚未留级）。
    pub current_cohort_year: Option<i32>,
    pub created_at: DateTime<Utc>,
}

impl Student {
    /// 返回当前届别（若未留级则等于原始入学年份）。
    pub fn effective_cohort_year(&self) -> i32 {
        self.current_cohort_year.unwrap_or(self.row.enrollment_year)
    }
}

/// 导入批次状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportStatus {
    Pending,
    Approved,
    Rejected,
}

impl ImportStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ImportStatus::Pending => "PENDING",
            ImportStatus::Approved => "APPROVED",
            ImportStatus::Rejected => "REJECTED",
        }
    }
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s {
            "PENDING" => Ok(ImportStatus::Pending),
            "APPROVED" => Ok(ImportStatus::Approved),
            "REJECTED" => Ok(ImportStatus::Rejected),
            _ => Err(DomainError::invalid("未知的导入状态")),
        }
    }
}

/// 一次 Excel 导入批次。
#[derive(Debug, Clone)]
pub struct ImportBatch {
    pub id: String,
    pub teacher_id: String,
    pub teacher_name: String,
    pub file_name: String,
    pub status: ImportStatus,
    pub rows: Vec<StudentRow>,
    pub review_note: String,
    pub reviewed_by: Option<String>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// 提交人所属学校。小管理员只能看/批自己学校的批次；
    /// None 表示学校隔离上线前的历史批次，只能由平台大管理员处理。
    pub school_id: Option<String>,
}

/// 导入范围：决定一次导入落库时写哪个学校。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportScope {
    /// 平台大管理员：沿用历史行为，不绑定学校（历史数据可直接导入）。
    PlatformWide,
    /// 学校小管理员：只能写本校；字符串为不可变 school_id。
    School(String),
}

impl ImportScope {
    pub fn school_id(&self) -> Option<&str> {
        match self {
            ImportScope::PlatformWide => None,
            ImportScope::School(id) => Some(id.as_str()),
        }
    }
}

/// 单份 Excel 的行数上限（一个年级也就几千人）。
pub const MAX_IMPORT_ROWS: usize = 5000;

/// 留级申请状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum RetentionStatus {
    Pending,
    Approved,
    Rejected,
}

impl RetentionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RetentionStatus::Pending => "PENDING",
            RetentionStatus::Approved => "APPROVED",
            RetentionStatus::Rejected => "REJECTED",
        }
    }
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s {
            "PENDING" => Ok(RetentionStatus::Pending),
            "APPROVED" => Ok(RetentionStatus::Approved),
            "REJECTED" => Ok(RetentionStatus::Rejected),
            _ => Err(DomainError::invalid("未知的留级申请状态")),
        }
    }
}

/// 留级特批申请记录。
#[derive(Debug, Clone)]
pub struct RetentionApplication {
    pub id: i64,
    pub student_id: i64,
    pub student_no: String,
    pub student_name: String,
    pub school_id: String,
    pub applicant_id: String,
    pub applicant_name: String,
    pub reason: String,
    pub current_cohort: i32,
    pub target_cohort: i32,
    pub target_class_id: String,
    pub target_class_name: String,
    pub status: RetentionStatus,
    pub reviewer_id: Option<String>,
    pub reviewer_name: Option<String>,
    pub review_note: String,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub applied_cohort: Option<i32>,
    pub created_at: DateTime<Utc>,
}
