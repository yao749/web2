use crate::error::{DomainError, DomainResult};

/// 可配置的教学平台能力；角色仍独立使用 STUDENT/TEACHER/ADMIN。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PlatformCapability {
    pub key: String,
    pub title: String,
}

impl PlatformCapability {
    pub const PROGRAMMING: &'static str = "programming";
    /// 编程练习仅面向信息技术学科，不按教师姓名或课程名称猜测。
    pub const PROGRAMMING_SUBJECT: &'static str = "信息技术";

    pub fn new(key: &str, title: &str) -> DomainResult<Self> {
        let key = key.trim().to_ascii_lowercase();
        let title = title.trim();
        if key.is_empty()
            || key.len() > 64
            || !key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err(DomainError::invalid("能力标识格式无效"));
        }
        if title.is_empty() || title.chars().count() > 100 {
            return Err(DomainError::invalid("能力名称不能为空且不能超过 100 个字"));
        }
        Ok(Self {
            key,
            title: title.to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TeacherCapabilityGrant {
    pub teacher_id: String,
    pub capability_key: String,
    pub granted_by: String,
    pub granted_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TeacherSubjectQualification {
    pub teacher_id: String,
    pub subject: String,
    /// None 表示平台级历史授权；Some 表示特定学校授权。
    pub school_id: Option<String>,
    pub granted_by: String,
    pub granted_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TeacherSubjectApplication {
    pub application_id: i64,
    pub school_id: String,
    pub school_name: String,
    pub teacher_id: String,
    pub subject: String,
    pub reason: String,
    pub status: String,
    pub review_note: String,
    pub created_at: chrono::NaiveDateTime,
}

pub fn validate_subject(raw: &str) -> DomainResult<String> {
    let subject = raw.trim();
    if subject.is_empty() || subject.chars().count() > 80 {
        return Err(DomainError::invalid("学科不能为空且不能超过 80 个字"));
    }
    if subject.chars().any(char::is_control) {
        return Err(DomainError::invalid("学科名称包含非法字符"));
    }
    Ok(subject.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_key_is_normalized_and_validated() {
        assert_eq!(
            PlatformCapability::new(" Programming ", "编程")
                .unwrap()
                .key,
            "programming"
        );
        assert!(PlatformCapability::new("bad key", "编程").is_err());
        assert!(PlatformCapability::new("chemistry_lab", "").is_err());
    }

    #[test]
    fn subject_is_trimmed_and_bounded() {
        assert_eq!(validate_subject(" 信息技术 ").unwrap(), "信息技术");
        assert!(validate_subject(" ").is_err());
    }
}
