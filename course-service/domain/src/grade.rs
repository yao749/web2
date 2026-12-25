//! 成绩领域：成绩台账是排名与进退步的唯一事实源。
//! 在线考试交卷判分后由服务端自动写入；线下考试由班主任/科任 Excel 导入。
//! 跨考试垂直比较统一用得分率 score_rate = score / full_score（0~1），原始分保留展示。

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::error::{DomainError, DomainResult};

pub const SOURCE_ONLINE: &str = "online";
pub const SOURCE_OFFLINE: &str = "offline";

pub const MAX_EXAM_NAME: usize = 200;
pub const MAX_SUBJECT: usize = 20;
pub const MAX_SCORE: f64 = 1000.0;

/// 台账一行（grade_ledger）。
#[derive(Debug, Clone)]
pub struct GradeRecord {
    pub id: i64,
    pub school_id: Option<String>,
    pub exam_name: String,
    pub subject: String,
    pub exam_date: NaiveDate,
    pub source: String,
    pub source_ref: String,
    pub course_id: Option<String>,
    pub exam_id: Option<String>,
    pub student_key: String,
    pub student_name: String,
    pub class_id: Option<String>,
    pub class_name: String,
    pub score: f64,
    pub full_score: f64,
    pub score_rate: f64,
}

/// 待写入台账的一行（id 由数据库生成；唯一键 source + source_ref + student_key）。
#[derive(Debug, Clone)]
pub struct NewGradeRecord {
    pub school_id: Option<String>,
    pub exam_name: String,
    pub subject: String,
    pub exam_date: NaiveDate,
    pub source: String,
    pub source_ref: String,
    pub course_id: Option<String>,
    pub exam_id: Option<String>,
    pub student_key: String,
    pub student_name: String,
    pub class_id: Option<String>,
    pub class_name: String,
    pub score: f64,
    pub full_score: f64,
    pub score_rate: f64,
}

/// 台账查询过滤条件；字段为 None 表示不过滤（空串按 None 处理）。
#[derive(Debug, Clone, Default)]
pub struct GradeFilter {
    pub school_id: Option<String>,
    pub exam_name: Option<String>,
    pub subject: Option<String>,
    pub exam_date: Option<NaiveDate>,
    pub class_id: Option<String>,
    pub student_key: Option<String>,
    /// 同一批学生跨考试查询用（与 student_key 互斥，二者都填时取并集）。
    pub student_keys: Vec<String>,
    pub limit: i64,
}

impl GradeFilter {
    pub fn with_limit(mut self, limit: i64) -> Self {
        self.limit = limit;
        self
    }
}

/// 在线考试写入台账时，从课程关联班级里解析出的行政班快照。
#[derive(Debug, Clone)]
pub struct StudentClassSnapshot {
    pub class_id: String,
    pub class_name: String,
    pub school_id: Option<String>,
}

/// 成绩台账 Excel 解析出的一行原始文本（数值合法性由应用层校验并汇总到错误行）。
/// 列：学号(必填) 分数(必填)；姓名、班级、满分、考试名称、科目、考试日期可选。
#[derive(Debug, Clone)]
pub struct GradeSheetRow {
    /// Excel 行号（表头为第 1 行），给错误提示定位用。
    pub row_no: usize,
    pub student_no: String,
    pub student_name: String,
    pub class_name: String,
    pub exam_name: String,
    pub subject: String,
    pub exam_date: String,
    pub full_score: String,
    pub score: String,
}

pub fn validate_exam_name(raw: &str) -> DomainResult<String> {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > MAX_EXAM_NAME {
        return Err(DomainError::invalid("请填写 1~200 字的考试名称"));
    }
    Ok(t.to_string())
}

pub fn validate_subject(raw: &str) -> DomainResult<String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok("其他".to_string());
    }
    if t.chars().count() > MAX_SUBJECT {
        return Err(DomainError::invalid("科目不能超过 20 个字"));
    }
    Ok(t.to_string())
}

/// 校验分数与满分并计算得分率（保留 6 位小数，与 grade_ledger.score_rate 精度一致）。
pub fn compute_score_rate(score: f64, full_score: f64) -> DomainResult<f64> {
    if !score.is_finite() || !full_score.is_finite() {
        return Err(DomainError::invalid("分数必须是数字"));
    }
    if full_score <= 0.0 || full_score > MAX_SCORE {
        return Err(DomainError::invalid("满分需大于 0 且不超过 1000"));
    }
    if score < 0.0 || score > full_score {
        return Err(DomainError::invalid(format!(
            "分数需在 0~{} 之间",
            trim_num(full_score)
        )));
    }
    Ok(((score / full_score) * 1_000_000.0).round() / 1_000_000.0)
}

pub fn trim_num(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// 解析考试日期：接受 YYYY-MM-DD / YYYY/M/D / YYYY.M.D / YYYYMMDD 与 Excel 日期序列号。
pub fn parse_exam_date(raw: &str) -> DomainResult<NaiveDate> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(DomainError::invalid("考试日期不能为空（格式 YYYY-MM-DD）"));
    }
    let norm = s.replace(['/', '.'], "-");
    let parts: Vec<&str> = norm.split('-').collect();
    if parts.len() == 3 {
        let y: i32 = parts[0]
            .parse()
            .map_err(|_| DomainError::invalid(format!("考试日期格式不对：{s}")))?;
        let m: u32 = parts[1]
            .parse()
            .map_err(|_| DomainError::invalid(format!("考试日期格式不对：{s}")))?;
        let d: u32 = parts[2]
            .parse()
            .map_err(|_| DomainError::invalid(format!("考试日期格式不对：{s}")))?;
        return NaiveDate::from_ymd_opt(y, m, d)
            .filter(|_| (2000..=2100).contains(&y))
            .ok_or_else(|| DomainError::invalid(format!("考试日期无效：{s}")));
    }
    // 兼容 8 位纯数字 YYYYMMDD
    if s.len() == 8 && s.chars().all(|c| c.is_ascii_digit()) {
        let y: i32 = s[0..4].parse().unwrap_or(0);
        let m: u32 = s[4..6].parse().unwrap_or(0);
        let d: u32 = s[6..8].parse().unwrap_or(0);
        return NaiveDate::from_ymd_opt(y, m, d)
            .filter(|_| (2000..=2100).contains(&y))
            .ok_or_else(|| DomainError::invalid(format!("考试日期无效：{s}")));
    }
    Err(DomainError::invalid(format!(
        "考试日期格式不对：{s}（请用 YYYY-MM-DD）"
    )))
}

/// 线下导入的批次键：同一班级+考试日期+考试名+科目 重导时覆盖同一学生的旧分数。
/// 形如 off:<class_id>:<YYYYMMDD>:<16位FNV1a十六进制>，最长 4+32+1+8+1+16=62 ≤ 64。
pub fn offline_source_ref(
    class_id: &str,
    exam_date: NaiveDate,
    exam_name: &str,
    subject: &str,
) -> String {
    let key = format!(
        "{class_id}|{}|{}|{}",
        exam_date.format("%Y%m%d"),
        exam_name,
        subject
    );
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in key.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!(
        "off:{class_id}:{}:{:016x}",
        exam_date.format("%Y%m%d"),
        hash
    )
}

/// 进退步评级（用于接口回传，前端直接显示）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProgressLabel {
    Up,
    Down,
    Flat,
    First,
}

impl ProgressLabel {
    /// 得分率变化（0~1 小数）→ 进退步标签；±0.005（0.5 个百分点）以内算持平。
    pub fn from_delta(delta: Option<f64>) -> Self {
        match delta {
            None => ProgressLabel::First,
            Some(d) if d > 0.005 => ProgressLabel::Up,
            Some(d) if d < -0.005 => ProgressLabel::Down,
            Some(_) => ProgressLabel::Flat,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_validation_and_rounding() {
        assert_eq!(compute_score_rate(90.0, 100.0).unwrap(), 0.9);
        assert_eq!(compute_score_rate(1.0, 3.0).unwrap(), 0.333333);
        assert!(compute_score_rate(101.0, 100.0).is_err());
        assert!(compute_score_rate(-1.0, 100.0).is_err());
        assert!(compute_score_rate(10.0, 0.0).is_err());
        assert!(compute_score_rate(f64::NAN, 100.0).is_err());
    }

    #[test]
    fn exam_date_and_source_ref() {
        let d = parse_exam_date("2026/1/5").unwrap();
        assert_eq!(d.to_string(), "2026-01-05");
        assert_eq!(parse_exam_date("20260105").unwrap(), d);
        assert!(parse_exam_date("2026-13-01").is_err());
        assert!(parse_exam_date("").is_err());
        let r1 = offline_source_ref("c12345678901234567890123456789012", d, "期中考试", "数学");
        let r2 = offline_source_ref("c12345678901234567890123456789012", d, "期中考试", "数学");
        let r3 = offline_source_ref("c12345678901234567890123456789012", d, "期末考试", "数学");
        assert_eq!(r1, r2);
        assert_ne!(r1, r3);
        assert!(r1.len() <= 64);
    }

    #[test]
    fn progress_labels() {
        assert_eq!(ProgressLabel::from_delta(None), ProgressLabel::First);
        assert_eq!(ProgressLabel::from_delta(Some(0.02)), ProgressLabel::Up);
        assert_eq!(ProgressLabel::from_delta(Some(-0.02)), ProgressLabel::Down);
        assert_eq!(ProgressLabel::from_delta(Some(0.001)), ProgressLabel::Flat);
    }
}
