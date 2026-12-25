use std::sync::Arc;

use chrono::{DateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::intern_request::{InternRequest, InternRequestKind};
use domain::intern_request_port::InternRequestRepository;
use domain::repository::TeacherRepository;
use domain::user::{Role, TeacherAccount};

/// 实习生提交转正/续期申请，平台管理员审批；审批与账号变更在仓储事务内完成。
pub struct InternRequestService {
    teachers: Arc<dyn TeacherRepository>,
    requests: Arc<dyn InternRequestRepository>,
}

impl InternRequestService {
    pub fn new(
        teachers: Arc<dyn TeacherRepository>,
        requests: Arc<dyn InternRequestRepository>,
    ) -> Self {
        Self { teachers, requests }
    }

    fn require_admin(admin: &TeacherAccount) -> DomainResult<()> {
        if admin.role != Role::Admin || admin.account_closed {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    fn validate_reason(reason: &str) -> DomainResult<&str> {
        let reason = reason.trim();
        if reason.chars().count() < 5 || reason.chars().count() > 500 {
            return Err(DomainError::invalid("申请说明需为 5~500 个字"));
        }
        Ok(reason)
    }

    fn validate_note(note: Option<&str>) -> DomainResult<Option<&str>> {
        let note = note.map(str::trim).filter(|value| !value.is_empty());
        if note
            .map(|value| value.chars().count() > 500)
            .unwrap_or(false)
        {
            return Err(DomainError::invalid("审批备注不能超过 500 个字"));
        }
        Ok(note)
    }

    /// 实习生在有效期内提交申请；登录和已有 token 仍受原到期时间限制。
    pub async fn request(
        &self,
        teacher: &TeacherAccount,
        kind: InternRequestKind,
        reason: &str,
        requested_expires_at: Option<DateTime<Utc>>,
    ) -> DomainResult<InternRequest> {
        teacher.ensure_access_active(Utc::now())?;
        if teacher.role != Role::Intern {
            return Err(DomainError::Forbidden);
        }
        let reason = Self::validate_reason(reason)?;
        let requested_expires_at = match kind {
            InternRequestKind::Convert => {
                if requested_expires_at.is_some() {
                    return Err(DomainError::invalid("转正申请无需填写使用期限"));
                }
                None
            }
            InternRequestKind::Renew => {
                let expiry = requested_expires_at
                    .ok_or_else(|| DomainError::invalid("继续实习需填写期望使用期限"))?;
                if expiry <= Utc::now() {
                    return Err(DomainError::invalid("期望使用期限必须晚于当前时间"));
                }
                if teacher
                    .access_expires_at
                    .map(|current| expiry <= current)
                    .unwrap_or(false)
                {
                    return Err(DomainError::invalid("续期期限必须晚于当前使用期限"));
                }
                Some(expiry)
            }
        };
        self.requests
            .request(&teacher.id, kind, reason, requested_expires_at, Utc::now())
            .await
    }

    pub async fn my_requests(&self, teacher: &TeacherAccount) -> DomainResult<Vec<InternRequest>> {
        if teacher.account_closed {
            return Err(DomainError::Forbidden);
        }
        self.requests.my_requests(&teacher.id).await
    }

    pub async fn list(
        &self,
        admin: &TeacherAccount,
        status: Option<&str>,
        school: Option<&str>,
    ) -> DomainResult<Vec<InternRequest>> {
        Self::require_admin(admin)?;
        let status = status.map(str::trim).filter(|value| !value.is_empty());
        if let Some(status) = status {
            if !matches!(status, "PENDING" | "APPROVED" | "REJECTED") {
                return Err(DomainError::invalid("申请状态无效"));
            }
        }
        let school = school.map(str::trim).filter(|value| !value.is_empty());
        if school
            .map(|value| value.chars().count() > 100)
            .unwrap_or(false)
        {
            return Err(DomainError::invalid("学校名称过长"));
        }
        self.requests.list_requests(status, school, 200).await
    }

    pub async fn review(
        &self,
        admin: &TeacherAccount,
        id: i64,
        approve: bool,
        approved_expires_at: Option<DateTime<Utc>>,
        note: Option<&str>,
    ) -> DomainResult<()> {
        Self::require_admin(admin)?;
        let note = Self::validate_note(note)?;
        let target = self
            .requests
            .find_request(id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let user_id = domain::user::UserId::new(&target.user_id)?;
        let account = self
            .teachers
            .find_by_id(&user_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if account.account_closed || account.role != Role::Intern {
            return Err(DomainError::conflict("账号已转正、注销或状态已变化"));
        }
        if !approve {
            return self
                .requests
                .reject(id, admin.id.as_str(), note, Utc::now())
                .await;
        }
        let approved_expires_at = match target.kind {
            InternRequestKind::Convert => None,
            InternRequestKind::Renew => {
                let expiry = approved_expires_at
                    .ok_or_else(|| DomainError::invalid("批准续期时必须确认新的使用期限"))?;
                if expiry <= Utc::now() {
                    return Err(DomainError::invalid("新的使用期限必须晚于当前时间"));
                }
                Some(expiry)
            }
        };
        self.requests
            .approve(id, admin.id.as_str(), note, approved_expires_at, Utc::now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use chrono::Duration;
    use domain::intern_request::InternRequestKind;
    use domain::user::{ApprovalStatus, PasswordHash, TeacherAccount, UserId};
    use std::sync::Mutex;

    struct FakeTeachers {
        account: TeacherAccount,
    }
    #[async_trait]
    impl TeacherRepository for FakeTeachers {
        async fn find_by_id(&self, _id: &UserId) -> DomainResult<Option<TeacherAccount>> {
            Ok(Some(self.account.clone()))
        }
        async fn find_student_by_school_and_no(
            &self,
            _school_id: &str,
            _student_no: &str,
        ) -> DomainResult<Option<TeacherAccount>> {
            Ok(None)
        }
        async fn is_active_teacher_member(
            &self,
            _school_id: &str,
            _user_id: &UserId,
        ) -> DomainResult<bool> {
            Ok(false)
        }
        async fn insert(&self, _account: &TeacherAccount) -> DomainResult<()> {
            Ok(())
        }
        async fn update_password(&self, _id: &UserId, _hash: &PasswordHash) -> DomainResult<()> {
            Ok(())
        }
        async fn change_password(&self, _id: &UserId, _hash: &PasswordHash) -> DomainResult<()> {
            Ok(())
        }
        async fn revoke_sessions(&self, _id: &UserId) -> DomainResult<()> {
            Ok(())
        }
        async fn find_by_email(&self, _email: &str) -> DomainResult<Option<TeacherAccount>> {
            Ok(None)
        }
        async fn set_email(&self, _id: &UserId, _email: &str) -> DomainResult<()> {
            Ok(())
        }
        async fn create_email_code(
            &self,
            _email: &str,
            _purpose: &str,
            _code_hash: &str,
            _expires_at: DateTime<Utc>,
        ) -> DomainResult<()> {
            Ok(())
        }
        async fn last_email_code_at(
            &self,
            _email: &str,
            _purpose: &str,
        ) -> DomainResult<Option<DateTime<Utc>>> {
            Ok(None)
        }
        async fn consume_email_code(
            &self,
            _email: &str,
            _purpose: &str,
            _code_hash: &str,
        ) -> DomainResult<bool> {
            Ok(false)
        }
        async fn note_email_code_failure(&self, _email: &str, _purpose: &str) -> DomainResult<()> {
            Ok(())
        }
        async fn list_pending_teachers(&self, _limit: i64) -> DomainResult<Vec<TeacherAccount>> {
            Ok(Vec::new())
        }
        async fn list_approved(&self, _limit: i64) -> DomainResult<Vec<TeacherAccount>> {
            Ok(Vec::new())
        }
        async fn set_approval(&self, _id: &UserId, _status: ApprovalStatus) -> DomainResult<()> {
            Ok(())
        }
        async fn mark_login_failure(
            &self,
            _id: &UserId,
            _max_fails: i32,
            _lock_minutes: i64,
        ) -> DomainResult<()> {
            Ok(())
        }
        async fn clear_login_failure(&self, _id: &UserId) -> DomainResult<()> {
            Ok(())
        }
        async fn set_active_session(&self, _id: &UserId, _session_id: &str) -> DomainResult<()> {
            Ok(())
        }
        async fn clear_active_session(&self, _id: &UserId, _session_id: &str) -> DomainResult<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeRequests {
        rows: Mutex<Vec<InternRequest>>,
        approvals: Mutex<Vec<(i64, Option<DateTime<Utc>>)>>,
    }
    #[async_trait]
    impl InternRequestRepository for FakeRequests {
        async fn request(
            &self,
            _user_id: &UserId,
            kind: InternRequestKind,
            reason: &str,
            requested_expires_at: Option<DateTime<Utc>>,
            now: DateTime<Utc>,
        ) -> DomainResult<InternRequest> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(row) = rows.iter().find(|r| r.status == "PENDING") {
                return Ok(row.clone());
            }
            let row = InternRequest {
                id: 1,
                user_id: "intern-1".into(),
                real_name: "实习生".into(),
                school: "测试校".into(),
                kind,
                reason: reason.into(),
                requested_expires_at,
                current_expires_at: None,
                approved_expires_at: None,
                status: "PENDING".into(),
                created_at: now,
                reviewed_at: None,
                review_note: None,
            };
            rows.push(row.clone());
            Ok(row)
        }
        async fn my_requests(&self, _user_id: &UserId) -> DomainResult<Vec<InternRequest>> {
            Ok(self.rows.lock().unwrap().clone())
        }
        async fn list_requests(
            &self,
            status: Option<&str>,
            _school: Option<&str>,
            _limit: i64,
        ) -> DomainResult<Vec<InternRequest>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|r| status.map(|s| r.status == s).unwrap_or(true))
                .cloned()
                .collect())
        }
        async fn find_request(&self, id: i64) -> DomainResult<Option<InternRequest>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.id == id)
                .cloned())
        }
        async fn reject(
            &self,
            id: i64,
            _reviewer: &str,
            _note: Option<&str>,
            _now: DateTime<Utc>,
        ) -> DomainResult<()> {
            self.rows
                .lock()
                .unwrap()
                .iter_mut()
                .find(|r| r.id == id)
                .unwrap()
                .status = "REJECTED".into();
            Ok(())
        }
        async fn approve(
            &self,
            id: i64,
            _reviewer: &str,
            _note: Option<&str>,
            approved_expires_at: Option<DateTime<Utc>>,
            _now: DateTime<Utc>,
        ) -> DomainResult<()> {
            self.approvals
                .lock()
                .unwrap()
                .push((id, approved_expires_at));
            self.rows
                .lock()
                .unwrap()
                .iter_mut()
                .find(|r| r.id == id)
                .unwrap()
                .status = "APPROVED".into();
            Ok(())
        }
    }

    fn account(role: Role) -> TeacherAccount {
        TeacherAccount {
            id: UserId::new("intern-1").unwrap(),
            real_name: "实习生".into(),
            school: "测试校".into(),
            role,
            password_hash: PasswordHash::from_raw("unused".into()),
            approval: ApprovalStatus::Approved,
            locked_until: None,
            active_session_id: None,
            email: None,
            email_verified: false,
            access_expires_at: Some(Utc::now() + Duration::days(1)),
            account_closed: false,
        }
    }

    #[tokio::test]
    async fn intern_can_request_convert_and_renew_and_admin_can_approve() {
        let requests = Arc::new(FakeRequests::default());
        let service = InternRequestService::new(
            Arc::new(FakeTeachers {
                account: account(Role::Intern),
            }),
            requests.clone(),
        );
        let intern = account(Role::Intern);
        let future = Utc::now() + Duration::days(10);
        let row = service
            .request(
                &intern,
                InternRequestKind::Renew,
                "希望继续实习",
                Some(future),
            )
            .await
            .unwrap();
        assert_eq!(row.kind, InternRequestKind::Renew);
        assert!(service
            .review(
                &account(Role::Admin),
                row.id,
                true,
                Some(future),
                Some("同意")
            )
            .await
            .is_ok());
        assert_eq!(requests.approvals.lock().unwrap()[0].1, Some(future));
        assert!(service
            .request(
                &account(Role::Teacher),
                InternRequestKind::Convert,
                "申请转为教师",
                None
            )
            .await
            .is_err());
    }

    #[tokio::test]
    async fn non_admin_and_invalid_renewal_are_rejected() {
        let requests = Arc::new(FakeRequests::default());
        let service = InternRequestService::new(
            Arc::new(FakeTeachers {
                account: account(Role::Intern),
            }),
            requests.clone(),
        );
        let intern = account(Role::Intern);
        let mut expired = intern.clone();
        expired.access_expires_at = Some(Utc::now() - Duration::days(1));
        assert!(service
            .request(
                &expired,
                InternRequestKind::Renew,
                "希望继续实习",
                Some(Utc::now() + Duration::days(10))
            )
            .await
            .is_err());
        assert!(service
            .request(
                &intern,
                InternRequestKind::Renew,
                "希望继续实习",
                Some(Utc::now() - Duration::days(1))
            )
            .await
            .is_err());
        service
            .request(
                &intern,
                InternRequestKind::Convert,
                "希望转为正式教师",
                None,
            )
            .await
            .unwrap();
        assert!(service.review(&intern, 1, true, None, None).await.is_err());
        assert!(requests.approvals.lock().unwrap().is_empty());
    }
}
