//! 教师课表：教师级（不挂在某门课程下）的上课时间与提醒设置。
//! Excel 解析出来的节次、图片课表手动补的节次都落在这里。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::{DomainError, DomainResult};

/// 一周中的一节课。weekday 用 1=周一 … 7=周日，和前端 Date#getDay 的转换保持一致。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleEntry {
    pub weekday: i32,
    /// HH:MM，允许为空（只录了“第几节”时提醒不可用，但课表仍可展示）
    #[serde(default)]
    pub start_time: String,
    #[serde(default)]
    pub end_time: String,
    pub title: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub class_name: String,
    #[serde(default)]
    pub note: String,
    /// 例如“第1节”“1-2节”，仅用于展示
    #[serde(default)]
    pub period: String,
    /// 周网格中的课程颜色，#RRGGBB；为空时前端按课程名自动配色
    #[serde(default)]
    pub color: String,
}

impl ScheduleEntry {
    pub fn normalize(mut self) -> DomainResult<Self> {
        self.title = self.title.trim().to_string();
        if self.title.is_empty() {
            return Err(DomainError::invalid("课程名称不能为空"));
        }
        if self.title.chars().count() > 80 {
            return Err(DomainError::invalid("课程名称不能超过 80 个字"));
        }
        if !(1..=7).contains(&self.weekday) {
            return Err(DomainError::invalid("星期必须在周一到周日之间"));
        }
        self.start_time = normalize_time(&self.start_time, "开始时间")?;
        self.end_time = normalize_time(&self.end_time, "结束时间")?;
        if !self.start_time.is_empty() && !self.end_time.is_empty() {
            let s = time_minutes(&self.start_time).unwrap_or(0);
            let e = time_minutes(&self.end_time).unwrap_or(0);
            if s >= e {
                return Err(DomainError::invalid(format!(
                    "「{}」的开始时间必须早于结束时间",
                    self.title
                )));
            }
        }
        self.location = trim_limit(&self.location, 100, "地点");
        self.class_name = trim_limit(&self.class_name, 100, "班级");
        self.note = trim_limit(&self.note, 200, "备注");
        self.period = trim_limit(&self.period, 40, "节次");
        self.color = normalize_color(&self.color);
        Ok(self)
    }

    /// 用于排序/提醒；没有具体时间返回 None。
    pub fn start_minutes(&self) -> Option<i32> {
        time_minutes(&self.start_time)
    }
}

/// 教师当前保存的课表。同一教师只保留一份，重新上传会替换。
#[derive(Debug, Clone)]
pub struct TeacherSchedule {
    pub teacher_id: String,
    pub title: String,
    /// excel / image / manual
    pub source_kind: String,
    pub original_name: String,
    pub stored_path: String,
    pub size: i64,
    pub entries: Vec<ScheduleEntry>,
    pub remind_minutes: i32,
    pub updated_at: DateTime<Utc>,
}

impl TeacherSchedule {
    pub const MAX_ENTRIES: usize = 300;
    pub const MAX_FILE_BYTES: i64 = 20 * 1024 * 1024;

    pub fn normalize_source_kind(raw: &str) -> String {
        match raw.trim().to_ascii_lowercase().as_str() {
            "image" => "image".to_string(),
            "manual" => "manual".to_string(),
            _ => "excel".to_string(),
        }
    }

    pub fn validate(&self) -> DomainResult<()> {
        if self.title.trim().chars().count() > 60 {
            return Err(DomainError::invalid("课表标题不能超过 60 个字"));
        }
        if !(0..=120).contains(&self.remind_minutes) {
            return Err(DomainError::invalid("提前提醒分钟需在 0~120 之间"));
        }
        if self.entries.len() > Self::MAX_ENTRIES {
            return Err(DomainError::invalid(format!(
                "一次最多保存 {} 节课",
                Self::MAX_ENTRIES
            )));
        }
        Ok(())
    }

    /// 校验并去重（同一天、同开始时间、同课程视为同一节）。
    pub fn normalized_entries(&self) -> DomainResult<Vec<ScheduleEntry>> {
        let mut out: Vec<ScheduleEntry> = Vec::new();
        for e in &self.entries {
            let n = e.clone().normalize()?;
            let dup = out.iter().any(|x| {
                x.weekday == n.weekday
                    && x.start_time == n.start_time
                    && x.title == n.title
                    && x.location == n.location
            });
            if !dup {
                out.push(n);
            }
            if out.len() > Self::MAX_ENTRIES {
                return Err(DomainError::invalid(format!(
                    "一次最多保存 {} 节课",
                    Self::MAX_ENTRIES
                )));
            }
        }
        Ok(out)
    }

    pub fn has_file(&self) -> bool {
        !self.stored_path.trim().is_empty()
    }
}

fn trim_limit(raw: &str, max: usize, field: &str) -> String {
    let s = raw.trim().to_string();
    if s.chars().count() > max {
        // 这里不直接报错，避免 Excel 单元格里的长备注导致整份课表传不上去
        s.chars().take(max).collect()
    } else {
        let _ = field;
        s
    }
}

/// 课程颜色只接受 #RGB / #RRGGBB；非法值直接清空，前端会自动配色。
fn normalize_color(raw: &str) -> String {
    let s = raw.trim().trim_start_matches('#').to_ascii_lowercase();
    if s.is_empty() {
        return String::new();
    }
    if s.len() == 3 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        let expanded: String = s.chars().flat_map(|c| [c, c]).collect();
        return format!("#{expanded}");
    }
    if s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        return format!("#{s}");
    }
    String::new()
}

/// 把 8:00 / 08：00 / 8点30 / 08:00-09:40 等抽出第一个时间，统一成 HH:MM。
pub fn parse_time(raw: &str) -> Option<String> {
    parse_time_span(raw).map(|(t, _)| t)
}

/// 从 byte 起点扫描第一个时间，同时返回时间结束位置（用于找第二段）。
fn parse_time_span(raw: &str) -> Option<(String, usize)> {
    let normalized = normalize_digits(raw);
    let bytes = normalized.as_bytes();
    let mut i = 0usize;
    while i + 2 < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_digit() && j - i < 2 {
                j += 1;
            }
            if j < bytes.len() && (bytes[j] == b':' || normalized[j..].starts_with('点')) {
                let h: u32 = normalized[i..j].parse().ok()?;
                let k = if bytes[j] == b':' { j + 1 } else { j + 3 };
                let mut m_end = k;
                while m_end < bytes.len() && bytes[m_end].is_ascii_digit() && m_end - k < 2 {
                    m_end += 1;
                }
                if m_end > k {
                    let m: u32 = normalized[k..m_end].parse().ok()?;
                    if h < 24 && m < 60 {
                        return Some((format!("{h:02}:{m:02}"), m_end));
                    }
                }
            }
        }
        i += 1;
    }
    None
}

/// 从一段文字中解析开始/结束时间；支持“08:00-08:45”“8:00～9:40”。
pub fn parse_time_range(raw: &str) -> (String, String) {
    let normalized = normalize_digits(raw);
    let Some((first, end_pos)) = parse_time_span(&normalized) else {
        return (String::new(), String::new());
    };
    let rest = &normalized[end_pos..];
    let second = parse_time_span(rest).map(|(t, _)| t).unwrap_or_default();
    (first, second)
}

fn normalize_time(raw: &str, field: &str) -> DomainResult<String> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    let parsed =
        parse_time(s).ok_or_else(|| DomainError::invalid(format!("{field}格式应为 HH:MM")))?;
    Ok(parsed)
}

fn time_minutes(raw: &str) -> Option<i32> {
    let s = parse_time(raw)?;
    let (h, m) = s.split_once(':')?;
    Some(h.parse::<i32>().ok()? * 60 + m.parse::<i32>().ok()?)
}

fn normalize_digits(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
            '：' => ':',
            '～' => '-',
            '—' => '-',
            '－' => '-',
            c => c,
        })
        .collect()
}
