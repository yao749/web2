//! 平台原生编程题库，不依赖旧 OJ 身份、班级或考试。
use domain::{
    error::{DomainError, DomainResult},
    platform_capability_port::PlatformCapabilityRepository,
    programming::{
        validate_test_cases, NewProgrammingProblem, NewProgrammingSubmission, ProblemId,
        ProgrammingProblemSummary, ProgrammingSample, ProgrammingSubmissionView,
        ProgrammingTestCase,
    },
    repository::ProgrammingProblemRepository,
    user::{ApprovalStatus, Role, TeacherAccount},
};
use std::sync::Arc;

pub struct ProgrammingService {
    problems: Arc<dyn ProgrammingProblemRepository>,
    capabilities: Arc<dyn PlatformCapabilityRepository>,
}

impl ProgrammingService {
    pub fn new(
        problems: Arc<dyn ProgrammingProblemRepository>,
        capabilities: Arc<dyn PlatformCapabilityRepository>,
    ) -> Self {
        Self {
            problems,
            capabilities,
        }
    }

    async fn authorize_teacher(&self, actor: &TeacherAccount) -> DomainResult<()> {
        if actor.role != Role::Teacher || actor.approval != ApprovalStatus::Approved {
            return Err(DomainError::Forbidden);
        }
        if !self
            .capabilities
            .has_subject(
                actor.id.as_str(),
                domain::platform_capability::PlatformCapability::PROGRAMMING_SUBJECT,
            )
            .await?
            || !self
                .capabilities
                .grant_for(actor.id.as_str(), "programming")
                .await?
        {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    pub async fn create(
        &self,
        actor: &TeacherAccount,
        input: NewProgrammingProblem,
    ) -> DomainResult<i64> {
        self.authorize_teacher(actor).await?;
        let problem = input.validate()?;
        // 首期只建教师私有草稿；公开发布须等题目可见性及考试防泄题策略就绪。
        if problem.is_public {
            return Err(DomainError::invalid("首期题库仅支持私有草稿"));
        }
        self.problems.create(&actor.id, &problem).await
    }

    pub async fn list_mine(
        &self,
        actor: &TeacherAccount,
        limit: i64,
    ) -> DomainResult<Vec<ProgrammingProblemSummary>> {
        self.authorize_teacher(actor).await?;
        self.problems
            .list_for_creator(&actor.id, limit.clamp(1, 200))
            .await
    }

    pub async fn replace_test_cases(
        &self,
        actor: &TeacherAccount,
        id: i64,
        cases: Vec<ProgrammingTestCase>,
    ) -> DomainResult<()> {
        self.authorize_teacher(actor).await?;
        let id = ProblemId::new(id)?;
        let cases = validate_test_cases(cases)?;
        if self
            .problems
            .replace_test_cases(&actor.id, &id, &cases)
            .await?
        {
            Ok(())
        } else {
            Err(DomainError::NotFound)
        }
    }

    pub async fn assign_to_course(
        &self,
        actor: &TeacherAccount,
        id: i64,
        course_id: &str,
    ) -> DomainResult<()> {
        self.authorize_teacher(actor).await?;
        if course_id.trim().is_empty() || course_id.len() > 32 {
            return Err(DomainError::invalid("课程编号无效"));
        }
        let id = ProblemId::new(id)?;
        if self
            .problems
            .assign_to_course(&actor.id, course_id, &id)
            .await?
        {
            Ok(())
        } else {
            Err(DomainError::NotFound)
        }
    }

    pub async fn course_assignments(
        &self,
        actor: &TeacherAccount,
        id: i64,
    ) -> DomainResult<Vec<String>> {
        self.authorize_teacher(actor).await?;
        let id = ProblemId::new(id)?;
        self.problems
            .list_course_assignments_for_owner(&actor.id, &id)
            .await?
            .ok_or(DomainError::NotFound)
    }

    pub async fn submit_practice(
        &self,
        actor: &TeacherAccount,
        request: NewProgrammingSubmission,
    ) -> DomainResult<ProgrammingSubmissionView> {
        if actor.role != Role::Student {
            return Err(DomainError::Forbidden);
        }
        if !self.problems.roster_identity_exists(&actor.id).await? {
            return Err(DomainError::Forbidden);
        }
        self.problems
            .create_practice_submission(&actor.id, &request.validate()?)
            .await
    }

    pub async fn my_submission(
        &self,
        actor: &TeacherAccount,
        submission_id: i64,
    ) -> DomainResult<ProgrammingSubmissionView> {
        if actor.role != Role::Student || !self.problems.roster_identity_exists(&actor.id).await? {
            return Err(DomainError::Forbidden);
        }
        if submission_id <= 0 {
            return Err(DomainError::invalid("提交编号无效"));
        }
        self.problems
            .find_practice_submission(&actor.id, submission_id)
            .await?
            .ok_or(DomainError::NotFound)
    }

    pub async fn list_for_student(
        &self,
        actor: &TeacherAccount,
    ) -> DomainResult<Vec<ProgrammingProblemSummary>> {
        if actor.role != Role::Student || !self.problems.roster_identity_exists(&actor.id).await? {
            return Err(DomainError::Forbidden);
        }
        self.problems.list_assigned_for_student(&actor.id).await
    }

    pub async fn samples_for_student(
        &self,
        actor: &TeacherAccount,
        id: i64,
    ) -> DomainResult<Vec<ProgrammingSample>> {
        if actor.role != Role::Student || !self.problems.roster_identity_exists(&actor.id).await? {
            return Err(DomainError::Forbidden);
        }
        let id = ProblemId::new(id)?;
        self.problems
            .list_samples_for_student(&actor.id, &id)
            .await?
            .ok_or(DomainError::NotFound)
    }

    /// 学生编程 AI 分析上下文：服务端校验学生身份、名册绑定与题目可见性，
    /// 只返回本人可见题目与公开样例，绝不带出隐藏测试点。
    pub async fn ai_context_for_student(
        &self,
        actor: &TeacherAccount,
        course_id: &str,
        problem_id: i64,
    ) -> DomainResult<(ProgrammingProblemSummary, Vec<ProgrammingSample>)> {
        if actor.role != Role::Student || !self.problems.roster_identity_exists(&actor.id).await? {
            return Err(DomainError::Forbidden);
        }
        let course = course_id.trim();
        if course.is_empty()
            || course.len() > 32
            || !course
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(DomainError::invalid("课程编号无效"));
        }
        let id = ProblemId::new(problem_id)?;
        let problem = self
            .problems
            .list_assigned_for_student(&actor.id)
            .await?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or(DomainError::NotFound)?;
        let samples = self
            .problems
            .list_samples_for_student(&actor.id, &id)
            .await?
            .ok_or(DomainError::NotFound)?;
        Ok((problem, samples))
    }

    pub async fn map_roster_identity(
        &self,
        actor: &TeacherAccount,
        student_id: &str,
        roster_student_id: i64,
    ) -> DomainResult<()> {
        if actor.role != Role::Admin || roster_student_id <= 0 {
            return Err(DomainError::Forbidden);
        }
        let student = domain::user::UserId::new(student_id)?;
        self.problems
            .map_roster_identity(&actor.id, &student, roster_student_id)
            .await
    }

    pub async fn unmap_roster_identity(
        &self,
        actor: &TeacherAccount,
        student_id: &str,
    ) -> DomainResult<()> {
        if actor.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        let student = domain::user::UserId::new(student_id)?;
        if self
            .problems
            .unmap_roster_identity(&actor.id, &student)
            .await?
        {
            Ok(())
        } else {
            Err(DomainError::NotFound)
        }
    }

    pub async fn unassign_from_course(
        &self,
        actor: &TeacherAccount,
        id: i64,
        course_id: &str,
    ) -> DomainResult<()> {
        self.authorize_teacher(actor).await?;
        let id = ProblemId::new(id)?;
        if self
            .problems
            .unassign_from_course(&actor.id, course_id, &id)
            .await?
        {
            Ok(())
        } else {
            Err(DomainError::NotFound)
        }
    }

    pub async fn list_test_cases_mine(
        &self,
        actor: &TeacherAccount,
        id: i64,
    ) -> DomainResult<Vec<ProgrammingTestCase>> {
        self.authorize_teacher(actor).await?;
        let id = ProblemId::new(id)?;
        self.problems
            .list_test_cases_for_owner(&actor.id, &id)
            .await?
            .ok_or(DomainError::NotFound)
    }

    pub async fn get_mine(
        &self,
        actor: &TeacherAccount,
        id: i64,
    ) -> DomainResult<ProgrammingProblemSummary> {
        self.authorize_teacher(actor).await?;
        let id = ProblemId::new(id)?;
        self.problems
            .find_owned(&actor.id, &id)
            .await?
            .ok_or(DomainError::NotFound)
    }

    pub async fn update_mine(
        &self,
        actor: &TeacherAccount,
        id: i64,
        input: NewProgrammingProblem,
    ) -> DomainResult<()> {
        self.authorize_teacher(actor).await?;
        let id = ProblemId::new(id)?;
        let problem = input.validate()?;
        if problem.is_public {
            return Err(DomainError::invalid("首期题库仅支持私有草稿"));
        }
        if self.problems.update_owned(&actor.id, &id, &problem).await? {
            Ok(())
        } else {
            Err(DomainError::NotFound)
        }
    }

    pub async fn archive_mine(&self, actor: &TeacherAccount, id: i64) -> DomainResult<()> {
        self.authorize_teacher(actor).await?;
        let id = ProblemId::new(id)?;
        if self.problems.archive_owned(&actor.id, &id).await? {
            Ok(())
        } else {
            Err(DomainError::NotFound)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use domain::{
        platform_capability::{
            PlatformCapability, TeacherCapabilityGrant, TeacherSubjectQualification,
        },
        user::{PasswordHash, UserId},
    };
    use std::sync::Mutex;

    #[derive(Default)]
    struct Problems {
        writes: Mutex<Vec<String>>,
        reads: Mutex<Vec<(String, i64)>>,
        identity: Mutex<bool>,
        accessible: Mutex<bool>,
        fail_identity: Mutex<bool>,
    }

    #[async_trait]
    impl ProgrammingProblemRepository for Problems {
        async fn create(&self, creator: &UserId, _: &NewProgrammingProblem) -> DomainResult<i64> {
            self.writes.lock().unwrap().push(creator.as_str().into());
            Ok(7)
        }
        async fn list_for_creator(
            &self,
            creator: &UserId,
            limit: i64,
        ) -> DomainResult<Vec<ProgrammingProblemSummary>> {
            self.reads
                .lock()
                .unwrap()
                .push((creator.as_str().into(), limit));
            Ok(vec![])
        }
        async fn list_public(&self, _: i64) -> DomainResult<Vec<ProgrammingProblemSummary>> {
            panic!("private teacher workflow must not query public catalog")
        }
        async fn replace_test_cases(
            &self,
            creator: &UserId,
            id: &ProblemId,
            _: &[ProgrammingTestCase],
        ) -> DomainResult<bool> {
            self.writes.lock().unwrap().push(creator.as_str().into());
            Ok(creator.as_str() == "teacher-1" && id.get() == 7)
        }
        async fn list_test_cases_for_owner(
            &self,
            creator: &UserId,
            id: &ProblemId,
        ) -> DomainResult<Option<Vec<ProgrammingTestCase>>> {
            self.reads
                .lock()
                .unwrap()
                .push((creator.as_str().into(), id.get()));
            if creator.as_str() != "teacher-1" || id.get() != 7 {
                return Ok(None);
            }
            Ok(Some(vec![ProgrammingTestCase {
                input: "secret input".into(),
                expected_output: "secret answer".into(),
                score: 100,
                is_sample: false,
            }]))
        }
        async fn list_course_assignments_for_owner(
            &self,
            creator: &UserId,
            id: &ProblemId,
        ) -> DomainResult<Option<Vec<String>>> {
            if creator.as_str() != "teacher-1" || id.get() != 7 {
                return Ok(None);
            }
            Ok(Some(vec!["course-1".into()]))
        }
        async fn list_assigned_for_student(
            &self,
            _: &UserId,
        ) -> DomainResult<Vec<ProgrammingProblemSummary>> {
            if !*self.accessible.lock().unwrap() {
                return Ok(vec![]);
            }
            let id = ProblemId::new(7)?;
            Ok(vec![ProgrammingProblemSummary {
                id,
                title: "求和".into(),
                description: None,
                difficulty: 1,
                time_limit_ms: 1000,
                memory_limit_mb: 256,
                language_key: "cpp".into(),
                creator_id: UserId::new("teacher-1")?,
                created_at: chrono::Utc::now(),
                course_id: None,
            }])
        }
        async fn list_samples_for_student(
            &self,
            _: &UserId,
            _: &ProblemId,
        ) -> DomainResult<Option<Vec<ProgrammingSample>>> {
            if !*self.accessible.lock().unwrap() {
                return Ok(None);
            }
            Ok(Some(vec![ProgrammingSample {
                input: "1".into(),
                expected_output: "1".into(),
            }]))
        }
        async fn assign_to_course(&self, _: &UserId, _: &str, _: &ProblemId) -> DomainResult<bool> {
            Ok(true)
        }
        async fn unassign_from_course(
            &self,
            _: &UserId,
            _: &str,
            _: &ProblemId,
        ) -> DomainResult<bool> {
            Ok(true)
        }
        async fn map_roster_identity(&self, _: &UserId, _: &UserId, _: i64) -> DomainResult<()> {
            Ok(())
        }
        async fn roster_identity_exists(&self, _: &UserId) -> DomainResult<bool> {
            if *self.fail_identity.lock().unwrap() {
                return Err(DomainError::internal("identity unavailable"));
            }
            Ok(*self.identity.lock().unwrap())
        }
        async fn unmap_roster_identity(&self, _: &UserId, _: &UserId) -> DomainResult<bool> {
            Ok(true)
        }
        async fn create_practice_submission(
            &self,
            _: &UserId,
            _: &NewProgrammingSubmission,
        ) -> DomainResult<ProgrammingSubmissionView> {
            Err(DomainError::internal("worker not connected in unit test"))
        }
        async fn find_practice_submission(
            &self,
            _: &UserId,
            _: i64,
        ) -> DomainResult<Option<ProgrammingSubmissionView>> {
            Ok(None)
        }
        async fn find_owned(
            &self,
            creator: &UserId,
            id: &ProblemId,
        ) -> DomainResult<Option<ProgrammingProblemSummary>> {
            self.reads
                .lock()
                .unwrap()
                .push((creator.as_str().into(), id.get()));
            if creator.as_str() != "teacher-1" || id.get() != 7 {
                return Ok(None);
            }
            Ok(Some(ProgrammingProblemSummary {
                id: id.clone(),
                title: "求和".into(),
                description: None,
                difficulty: 1,
                time_limit_ms: 1000,
                memory_limit_mb: 256,
                language_key: "cpp".into(),
                creator_id: creator.clone(),
                created_at: chrono::Utc::now(),
                course_id: None,
            }))
        }
        async fn update_owned(
            &self,
            creator: &UserId,
            id: &ProblemId,
            _: &NewProgrammingProblem,
        ) -> DomainResult<bool> {
            self.writes.lock().unwrap().push(creator.as_str().into());
            Ok(creator.as_str() == "teacher-1" && id.get() == 7)
        }
        async fn archive_owned(&self, creator: &UserId, id: &ProblemId) -> DomainResult<bool> {
            self.writes.lock().unwrap().push(creator.as_str().into());
            Ok(creator.as_str() == "teacher-1" && id.get() == 7)
        }
    }

    struct Capabilities {
        subject: bool,
        granted: bool,
        fail: bool,
    }
    #[async_trait]
    impl PlatformCapabilityRepository for Capabilities {
        async fn has_subject(&self, _: &str, subject: &str) -> DomainResult<bool> {
            assert_eq!(subject, "信息技术");
            if self.fail {
                return Err(DomainError::internal("capability storage unavailable"));
            }
            Ok(self.subject)
        }
        async fn grant_for(&self, _: &str, key: &str) -> DomainResult<bool> {
            assert_eq!(key, "programming");
            Ok(self.granted)
        }
        async fn list_catalog(&self) -> DomainResult<Vec<PlatformCapability>> {
            unreachable!()
        }
        async fn list_teacher_grants(&self, _: &str) -> DomainResult<Vec<TeacherCapabilityGrant>> {
            unreachable!()
        }
        async fn list_teacher_subjects(
            &self,
            _: &str,
        ) -> DomainResult<Vec<TeacherSubjectQualification>> {
            unreachable!()
        }
        async fn submit_subject_application(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
        ) -> DomainResult<i64> {
            unreachable!()
        }
        async fn list_my_subject_applications(
            &self,
            _: &str,
        ) -> DomainResult<Vec<domain::platform_capability::TeacherSubjectApplication>> {
            unreachable!()
        }
        async fn list_school_subject_applications(
            &self,
            _: &str,
        ) -> DomainResult<Vec<domain::platform_capability::TeacherSubjectApplication>> {
            unreachable!()
        }
        async fn review_subject_application(
            &self,
            _: i64,
            _: &str,
            _: &str,
            _: bool,
            _: &str,
        ) -> DomainResult<()> {
            unreachable!()
        }
        async fn set_school_subject(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: bool,
            _: &str,
        ) -> DomainResult<()> {
            unreachable!()
        }
        async fn list_school_teacher_subjects(
            &self,
            _: &str,
            _: &str,
        ) -> DomainResult<Vec<TeacherSubjectQualification>> {
            unreachable!()
        }
        async fn set_capability(&self, _: &str, _: &str, _: bool, _: &str) -> DomainResult<()> {
            unreachable!()
        }
        async fn set_subject(&self, _: &str, _: &str, _: bool, _: &str) -> DomainResult<()> {
            unreachable!()
        }
        async fn resolve_oj_identity(&self, _: &str, _: &str) -> DomainResult<String> {
            panic!("native programming must not resolve legacy OJ identity")
        }
        async fn set_oj_identity(&self, _: &str, _: Option<&str>, _: &str) -> DomainResult<()> {
            unreachable!()
        }
        async fn list_oj_identity(&self, _: &str) -> DomainResult<Option<String>> {
            unreachable!()
        }
    }

    fn actor() -> TeacherAccount {
        let mut account = TeacherAccount::new(
            UserId::new("teacher-1").unwrap(),
            "教师".into(),
            "学校".into(),
            PasswordHash::from_raw("unused".into()),
        )
        .unwrap();
        account.approval = ApprovalStatus::Approved;
        account
    }
    fn input() -> NewProgrammingProblem {
        NewProgrammingProblem {
            title: "求和".into(),
            description: None,
            difficulty: 1,
            time_limit_ms: 1000,
            memory_limit_mb: 256,
            language_key: "cpp".into(),
            is_public: false,
        }
    }
    fn service(subject: bool, granted: bool, fail: bool) -> (ProgrammingService, Arc<Problems>) {
        let problems = Arc::new(Problems::default());
        (
            ProgrammingService::new(
                problems.clone(),
                Arc::new(Capabilities {
                    subject,
                    granted,
                    fail,
                }),
            ),
            problems,
        )
    }

    #[tokio::test]
    async fn creation_uses_platform_actor_without_legacy_identity() {
        let (service, repo) = service(true, true, false);
        assert_eq!(service.create(&actor(), input()).await.unwrap(), 7);
        assert_eq!(*repo.writes.lock().unwrap(), vec!["teacher-1"]);
    }

    #[tokio::test]
    async fn course_assignments_are_owner_scoped() {
        let (service, _) = service(true, true, false);
        assert_eq!(
            service.course_assignments(&actor(), 7).await.unwrap(),
            vec!["course-1".to_string()]
        );
        assert!(matches!(
            service.course_assignments(&actor(), 8).await,
            Err(DomainError::NotFound)
        ));
    }

    #[tokio::test]
    async fn non_teachers_and_unapproved_accounts_cannot_read_or_write() {
        let (service, repo) = service(true, true, false);
        for role in [Role::Student, Role::Admin] {
            let mut actor = actor();
            actor.role = role;
            assert!(matches!(
                service.create(&actor, input()).await,
                Err(DomainError::Forbidden)
            ));
            assert!(matches!(
                service.list_mine(&actor, 10).await,
                Err(DomainError::Forbidden)
            ));
        }
        for approval in [ApprovalStatus::Pending, ApprovalStatus::Rejected] {
            let mut actor = actor();
            actor.approval = approval;
            assert!(matches!(
                service.create(&actor, input()).await,
                Err(DomainError::Forbidden)
            ));
            assert!(matches!(
                service.list_mine(&actor, 10).await,
                Err(DomainError::Forbidden)
            ));
        }
        assert!(repo.writes.lock().unwrap().is_empty());
        assert!(repo.reads.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn qualification_and_capability_are_both_required() {
        for (subject, granted) in [(false, false), (false, true), (true, false)] {
            let (service, repo) = service(subject, granted, false);
            assert!(matches!(
                service.create(&actor(), input()).await,
                Err(DomainError::Forbidden)
            ));
            assert!(matches!(
                service.list_mine(&actor(), 10).await,
                Err(DomainError::Forbidden)
            ));
            assert!(repo.writes.lock().unwrap().is_empty());
            assert!(repo.reads.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn authorization_storage_failure_fails_closed() {
        let (service, repo) = service(true, true, true);
        assert!(service.create(&actor(), input()).await.is_err());
        assert!(service.list_mine(&actor(), 10).await.is_err());
        assert!(repo.writes.lock().unwrap().is_empty());
        assert!(repo.reads.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn public_or_invalid_drafts_never_reach_repository() {
        let (service, repo) = service(true, true, false);
        let mut public = input();
        public.is_public = true;
        assert!(service.create(&actor(), public).await.is_err());
        let mut invalid = input();
        invalid.title = " ".into();
        assert!(service.create(&actor(), invalid).await.is_err());
        assert!(repo.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn detail_update_and_archive_are_owner_scoped() {
        let (service, repo) = service(true, true, false);
        assert!(service.get_mine(&actor(), 7).await.is_ok());
        assert!(matches!(
            service.get_mine(&actor(), 8).await,
            Err(DomainError::NotFound)
        ));
        assert!(service.update_mine(&actor(), 7, input()).await.is_ok());
        assert!(matches!(
            service.update_mine(&actor(), 8, input()).await,
            Err(DomainError::NotFound)
        ));
        assert!(service.archive_mine(&actor(), 7).await.is_ok());
        assert!(matches!(
            service.archive_mine(&actor(), 8).await,
            Err(DomainError::NotFound)
        ));
        let mut other = actor();
        other.id = UserId::new("teacher-2").unwrap();
        assert!(matches!(
            service.get_mine(&other, 7).await,
            Err(DomainError::NotFound)
        ));
        assert!(matches!(
            service.update_mine(&other, 7, input()).await,
            Err(DomainError::NotFound)
        ));
        assert!(matches!(
            service.archive_mine(&other, 7).await,
            Err(DomainError::NotFound)
        ));
        let mut admin = actor();
        admin.role = Role::Admin;
        assert!(matches!(
            service.get_mine(&admin, 7).await,
            Err(DomainError::Forbidden)
        ));
        assert_eq!(
            *repo.writes.lock().unwrap(),
            vec![
                "teacher-1",
                "teacher-1",
                "teacher-1",
                "teacher-1",
                "teacher-2",
                "teacher-2"
            ]
        );
    }

    #[tokio::test]
    async fn test_cases_require_owner_and_teacher_capability() {
        let (service, repo) = service(true, true, false);
        let private = service.list_test_cases_mine(&actor(), 7).await.unwrap();
        assert_eq!(private[0].expected_output, "secret answer");
        assert!(!private[0].is_sample);
        let mut other = actor();
        other.id = UserId::new("teacher-2").unwrap();
        assert!(matches!(
            service.list_test_cases_mine(&other, 7).await,
            Err(DomainError::NotFound)
        ));
        assert!(matches!(
            service.replace_test_cases(&other, 7, vec![]).await,
            Err(DomainError::NotFound)
        ));
        assert_eq!(
            *repo.reads.lock().unwrap(),
            vec![("teacher-1".into(), 7), ("teacher-2".into(), 7)]
        );
        assert_eq!(*repo.writes.lock().unwrap(), vec!["teacher-2"]);
        for role in [Role::Student, Role::Admin] {
            other.role = role;
            assert!(matches!(
                service.list_test_cases_mine(&other, 7).await,
                Err(DomainError::Forbidden)
            ));
            assert!(matches!(
                service.replace_test_cases(&other, 7, vec![]).await,
                Err(DomainError::Forbidden)
            ));
        }
    }

    #[tokio::test]
    async fn invalid_test_cases_fail_before_repository_mutation() {
        let (service, repo) = service(true, true, false);
        let oversized = ProgrammingTestCase {
            input: "x".repeat(262_145),
            expected_output: "".into(),
            score: 0,
            is_sample: false,
        };
        assert!(service
            .replace_test_cases(&actor(), 7, vec![oversized])
            .await
            .is_err());
        assert!(repo.writes.lock().unwrap().is_empty());
        let mut no_capability = actor();
        no_capability.role = Role::Admin;
        assert!(matches!(
            service.replace_test_cases(&no_capability, 7, vec![]).await,
            Err(DomainError::Forbidden)
        ));
        assert!(repo.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn student_reads_require_identity_and_course_access() {
        let (service, repo) = service(true, true, false);
        let mut student = actor();
        student.role = Role::Student;
        assert!(matches!(
            service.list_for_student(&student).await,
            Err(DomainError::Forbidden)
        ));
        assert!(matches!(
            service.samples_for_student(&student, 7).await,
            Err(DomainError::Forbidden)
        ));
        *repo.identity.lock().unwrap() = true;
        assert!(service.list_for_student(&student).await.unwrap().is_empty());
        assert!(matches!(
            service.samples_for_student(&student, 7).await,
            Err(DomainError::NotFound)
        ));
        *repo.accessible.lock().unwrap() = true;
        assert_eq!(service.list_for_student(&student).await.unwrap().len(), 1);
        assert_eq!(
            service.samples_for_student(&student, 7).await.unwrap()[0].expected_output,
            "1"
        );
        let (problem, samples) = service
            .ai_context_for_student(&student, "course-1", 7)
            .await
            .unwrap();
        assert_eq!(problem.title, "求和");
        assert_eq!(samples[0].expected_output, "1");
        assert!(matches!(
            service
                .ai_context_for_student(&student, "course-1", 8)
                .await,
            Err(DomainError::NotFound)
        ));
        assert!(matches!(
            service.ai_context_for_student(&student, "../bad", 7).await,
            Err(DomainError::Invalid(_))
        ));
        *repo.identity.lock().unwrap() = false;
        assert!(matches!(
            service.samples_for_student(&student, 7).await,
            Err(DomainError::Forbidden)
        ));
        assert!(matches!(
            service
                .ai_context_for_student(&student, "course-1", 7)
                .await,
            Err(DomainError::Forbidden)
        ));
    }

    #[tokio::test]
    async fn student_submission_requires_explicit_identity_and_student_role() {
        let (service, repo) = service(true, true, false);
        let request = NewProgrammingSubmission {
            problem_id: ProblemId::new(7).unwrap(),
            course_id: "course-1".into(),
            request_key: "retry-1".into(),
            language_key: "cpp".into(),
            source_code: "int main() {}".into(),
        };
        assert!(matches!(
            service.submit_practice(&actor(), request.clone()).await,
            Err(DomainError::Forbidden)
        ));
        *repo.identity.lock().unwrap() = true;
        assert!(matches!(
            service.submit_practice(&actor(), request.clone()).await,
            Err(DomainError::Forbidden)
        ));
        let mut student = actor();
        student.role = Role::Student;
        assert!(matches!(
            service.submit_practice(&student, request.clone()).await,
            Err(DomainError::Internal(_))
        ));
        assert!(matches!(
            service.my_submission(&actor(), 1).await,
            Err(DomainError::Forbidden)
        ));
        assert!(matches!(
            service.my_submission(&student, 0).await,
            Err(DomainError::Invalid(_))
        ));
        assert!(repo.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn student_reads_fail_closed_on_role_or_identity_failure() {
        let (service, repo) = service(true, true, false);
        *repo.identity.lock().unwrap() = true;
        *repo.accessible.lock().unwrap() = true;
        for role in [Role::Teacher, Role::Admin] {
            let mut account = actor();
            account.role = role;
            assert!(matches!(
                service.list_for_student(&account).await,
                Err(DomainError::Forbidden)
            ));
            assert!(matches!(
                service.samples_for_student(&account, 7).await,
                Err(DomainError::Forbidden)
            ));
            if role != Role::Admin {
                assert!(matches!(
                    service.map_roster_identity(&account, "student-1", 1).await,
                    Err(DomainError::Forbidden)
                ));
            }
        }
        let mut student = actor();
        student.role = Role::Student;
        *repo.fail_identity.lock().unwrap() = true;
        assert!(service.samples_for_student(&student, 7).await.is_err());
        assert!(service.list_for_student(&student).await.is_err());
        assert!(matches!(
            service.map_roster_identity(&student, "student-1", 1).await,
            Err(DomainError::Forbidden)
        ));
    }

    #[tokio::test]
    async fn teacher_listing_is_owner_scoped_and_bounded() {
        let (service, repo) = service(true, true, false);
        service.list_mine(&actor(), 0).await.unwrap();
        service.list_mine(&actor(), i64::MAX).await.unwrap();
        assert_eq!(
            *repo.reads.lock().unwrap(),
            vec![("teacher-1".into(), 1), ("teacher-1".into(), 200)]
        );
    }
}
