use chrono::{DateTime, Utc};

/// 学生在一道题上的作答。
#[derive(Debug, Clone)]
pub struct DeckAnswer {
    pub material_id: String,
    pub course_id: String,
    /// 学生标识（学号或姓名，前端自报，只用于区分同一份课件下的不同人）
    pub student_key: String,
    pub student_name: String,
    pub question_id: String,
    pub q_type: String,
    /// 归一化后的作答字符串（多选为逗号分隔的下标）
    pub answer: String,
    pub correct: bool,
    pub updated_at: Option<DateTime<Utc>>,
}

/// 看板 / 成长曲线用的轻装作答行：只带聚合需要的字段，
/// 不含 answer 正文（TEXT，可能很长）与时间戳。多份课件一次 IN 取回，
/// 消掉「每份课件查一次 + 拉全量正文」的 N+1。
#[derive(Debug, Clone, Default)]
pub struct DeckAnswerAggregate {
    pub material_id: String,
    pub student_key: String,
    pub student_name: String,
    pub question_id: String,
    pub total: i64,
    pub correct: i64,
}

impl DeckAnswer {
    pub const MAX_STUDENT_KEY: usize = 64;
    pub const MAX_STUDENT_NAME: usize = 60;
    pub const MAX_ANSWER_CHARS: usize = 2000;

    /// 学生标识归一化：去空格、转小写，便于同名/同学号去重
    pub fn normalize_student_key(raw: &str) -> String {
        raw.trim().to_lowercase()
    }
}

/// 姓名比对：折叠连续空白 + 忽略大小写。用于匿名查本人记录时的二次校验
/// （只知道学号不足以读走别人的作答/成绩）。
pub fn name_matches(expected: &str, stored: &str) -> bool {
    let norm = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let e = norm(expected);
    !e.is_empty() && e == norm(stored)
}

/// 成长趋势业务规则：有作答的正确率序列 → 后半段均值 − 前半段均值（百分点）。
/// 少于 4 个有作答的点判不了趋势，返回 None；None 元素（未作答）不参与计算。
pub fn growth_trend(rates: &[Option<f64>]) -> Option<f64> {
    let vals: Vec<f64> = rates.iter().filter_map(|r| *r).collect();
    if vals.len() < 4 {
        return None;
    }
    let mid = vals.len() / 2;
    let first: f64 = vals[..mid].iter().sum::<f64>() / mid as f64;
    let second: f64 = vals[mid..].iter().sum::<f64>() / (vals.len() - mid) as f64;
    Some(second - first)
}

/// 班级排名进退步规则：名次序列 → 前半段平均名次 − 后半段平均名次（四舍五入取整）。
/// 名次越小越好，所以差值为正 = 进步了几名；少于 4 个有作答的点返回 None。
pub fn rank_trend(ranks: &[Option<i64>]) -> Option<i64> {
    let vals: Vec<f64> = ranks.iter().filter_map(|r| r.map(|v| v as f64)).collect();
    if vals.len() < 4 {
        return None;
    }
    let mid = vals.len() / 2;
    let first = vals[..mid].iter().sum::<f64>() / mid as f64;
    let second = vals[mid..].iter().sum::<f64>() / (vals.len() - mid) as f64;
    Some((first - second).round() as i64)
}

/// 班级名单里的一位学生。
///
/// 名单只由教师粘贴维护，用来回答“这节课谁还没提交 / 谁没来”，
/// 与 deck_answer 里出现的学号互相独立：没交作业的人也要在名单里。
#[derive(Debug, Clone)]
pub struct RosterStudent {
    pub key: String,
    pub name: String,
}

impl RosterStudent {
    pub const MAX_ROWS: usize = 1000;

    /// 解析教师粘贴的名单：每行“学号”或“学号,姓名”，也容忍空格/制表符/顿号分隔。
    /// 返回去重后的名单（同一学号保留最后一次出现的姓名）。
    pub fn parse_list(raw: &str) -> Vec<Self> {
        let mut out: Vec<Self> = Vec::new();
        for line in raw.lines() {
            let line = line.trim().trim_start_matches(['-', '*', '·']).trim();
            if line.is_empty() {
                continue;
            }
            let parts: Vec<&str> = line
                .split(['\t', '，', ',', '、', '|', ' '])
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            let Some(first) = parts.first() else { continue };
            let key = DeckAnswer::normalize_student_key(first);
            if key.is_empty() || key.chars().count() > DeckAnswer::MAX_STUDENT_KEY {
                continue;
            }
            let name: String = parts
                .get(1)
                .map(|s| s.to_string())
                .unwrap_or_default()
                .chars()
                .take(DeckAnswer::MAX_STUDENT_NAME)
                .collect();
            if let Some(existing) = out.iter_mut().find(|s| s.key == key) {
                if !name.is_empty() {
                    existing.name = name;
                }
            } else {
                out.push(Self { key, name });
                if out.len() >= Self::MAX_ROWS {
                    break;
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_student_key_trims_and_lowercases() {
        assert_eq!(DeckAnswer::normalize_student_key("  ABC123 "), "abc123");
        assert_eq!(DeckAnswer::normalize_student_key(""), "");
    }

    #[test]
    fn name_matches_folds_whitespace_and_case() {
        assert!(name_matches(" 陈七 ", "陈七"));
        assert!(name_matches("Zhang  San", "zhang san"));
        assert!(name_matches("张三", "张三"));
        assert!(name_matches("张  三", "张 三"));
        assert!(!name_matches("李四", "张三"));
        assert!(!name_matches("", "张三"));
        assert!(!name_matches("   ", "张三"));
    }

    #[test]
    fn growth_trend_needs_four_points() {
        assert_eq!(growth_trend(&[Some(10.0), Some(20.0), Some(30.0)]), None);
        assert_eq!(growth_trend(&[]), None);
    }

    #[test]
    fn growth_trend_positive_when_improving() {
        // 前半段均值 20，后半段均值 60 → +40 个百分点
        let t = growth_trend(&[Some(10.0), Some(30.0), Some(50.0), Some(70.0)]).unwrap();
        assert!((t - 40.0).abs() < 1e-9);
        // None（未作答）不参与计算
        let t2 = growth_trend(&[None, Some(10.0), Some(30.0), Some(50.0), Some(70.0)]).unwrap();
        assert!((t2 - 40.0).abs() < 1e-9);
    }

    #[test]
    fn rank_trend_positive_when_rank_improves() {
        // 名次越小越好：前半段均值 8，后半段均值 2 → 进步 6 名
        let t = rank_trend(&[Some(9), Some(7), Some(3), Some(1)]).unwrap();
        assert_eq!(t, 6);
        assert_eq!(rank_trend(&[Some(1), Some(2)]), None);
    }

    #[test]
    fn roster_parse_dedup_and_separators() {
        let list = RosterStudent::parse_list(
            "20261096,张三\n20261097 李四\n20261096，张三丰\n\n- 20261098、王五",
        );
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].key, "20261096");
        assert_eq!(list[0].name, "张三丰"); // 同学号保留最后一次姓名
        assert_eq!(list[1].name, "李四");
        assert_eq!(list[2].key, "20261098");
    }
}
