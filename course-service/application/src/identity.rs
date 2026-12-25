use domain::error::{DomainError, DomainResult};
use domain::repository::RosterRepository;

/// 匿名写通道的身份校验。学号必须已在课程名册且名册姓名非空，
/// 不能通过“名册里没这个学号/姓名没填”绕过；严格登录模式下由入口直接拒绝匿名。
pub async fn assert_roster_name(
    roster: &dyn RosterRepository,
    course_id: &str,
    key: &str,
    name: &str,
) -> DomainResult<()> {
    let cid = domain::course::CourseId::new(course_id)?;
    let students = roster.list(&cid).await?;
    let k = key.trim().to_lowercase();
    let Some(s) = students.iter().find(|s| s.key.trim().to_lowercase() == k) else {
        return Err(DomainError::Forbidden);
    };
    let roster_name = s.name.trim();
    if roster_name.is_empty() || !domain::deck::name_matches(name, roster_name) {
        return Err(DomainError::Forbidden);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use domain::course::CourseId;
    use domain::deck::RosterStudent;

    struct FixedRoster(Vec<RosterStudent>);

    #[async_trait]
    impl RosterRepository for FixedRoster {
        async fn list(&self, _course: &CourseId) -> DomainResult<Vec<RosterStudent>> {
            Ok(self.0.clone())
        }

        async fn entries(&self, _course: &CourseId) -> DomainResult<Vec<(RosterStudent, String)>> {
            Ok(self
                .0
                .iter()
                .cloned()
                .map(|s| (s, "exception".to_string()))
                .collect())
        }

        async fn class_student_key(
            &self,
            _course: &CourseId,
            _class_id: &str,
            _platform_user_id: &str,
        ) -> DomainResult<Option<String>> {
            unreachable!()
        }

        async fn replace(
            &self,
            _course: &CourseId,
            _students: &[RosterStudent],
        ) -> DomainResult<()> {
            unreachable!()
        }
    }

    fn roster() -> FixedRoster {
        FixedRoster(vec![
            RosterStudent {
                key: "20261005".into(),
                name: "陈七".into(),
            },
            RosterStudent {
                key: "20261006".into(),
                name: "  ".into(),
            },
        ])
    }

    #[tokio::test]
    async fn rejects_missing_roster_entry_and_blank_roster_name() {
        let roster = roster();
        assert!(
            assert_roster_name(&roster, "course-1", "99999999", "任何人")
                .await
                .is_err()
        );
        assert!(
            assert_roster_name(&roster, "course-1", "20261006", "任何人")
                .await
                .is_err()
        );
        assert!(
            assert_roster_name(&roster, "course-1", "20261005", "冒名者")
                .await
                .is_err()
        );
        assert!(assert_roster_name(&roster, "course-1", "20261005", "陈七")
            .await
            .is_ok());
    }
}
