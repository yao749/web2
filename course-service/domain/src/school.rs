use crate::error::{DomainError, DomainResult};
use crate::school_membership::SchoolId;

/// A tenant entity. `school_id` is an immutable key; `name` is display-only and
/// may be changed later, so authorization must never depend on the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct School {
    id: SchoolId,
    name: String,
    active: bool,
}

impl School {
    pub fn new(id: SchoolId, name: impl Into<String>) -> DomainResult<Self> {
        let name = name.into().trim().to_string();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(DomainError::invalid("学校名称不能为空且不能超过 100 字"));
        }
        Ok(Self {
            id,
            name,
            active: true,
        })
    }

    /// 从持久化状态恢复，不能把停用学校重新构造成有效学校。
    pub fn restore(id: SchoolId, name: impl Into<String>, status: &str) -> DomainResult<Self> {
        let mut school = Self::new(id, name)?;
        school.active = match status {
            "active" => true,
            "suspended" => false,
            _ => return Err(DomainError::internal("未知学校状态")),
        };
        Ok(school)
    }

    pub fn id(&self) -> &SchoolId {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_active(&self) -> bool {
        self.active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn school_requires_valid_key_and_bounded_name() {
        assert!(School::new(SchoolId::new("s1").unwrap(), "第一中学").is_ok());
        assert!(School::new(SchoolId::new("s1").unwrap(), "  ").is_err());
        assert!(School::new(SchoolId::new("s1").unwrap(), "校".repeat(101)).is_err());
    }

    #[test]
    fn restores_status_and_rejects_unknown_state() {
        let id = SchoolId::new("s1").unwrap();
        assert!(!School::restore(id.clone(), "学校", "suspended")
            .unwrap()
            .is_active());
        assert!(School::restore(id.clone(), "学校", "active")
            .unwrap()
            .is_active());
        assert!(School::restore(id, "学校", "invalid").is_err());
    }

    #[test]
    fn trims_name_and_starts_active() {
        let school = School::new(SchoolId::new("s1").unwrap(), "  第一中学  ").unwrap();
        assert_eq!(school.name(), "第一中学");
        assert!(school.is_active());
    }
}
