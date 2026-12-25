use async_trait::async_trait;

use crate::certificate::TeacherCertificate;
use crate::course::{Course, CourseId, CourseStat};
use crate::deck::{DeckAnswer, DeckAnswerAggregate};
use crate::error::DomainResult;
use crate::file::CourseFile;
use crate::lesson::{Lesson, LiveSession, Material};
use crate::schedule::TeacherSchedule;
use crate::session::UserSession;
use crate::suggestion::TeacherSuggestion;
use crate::theme::TeacherTheme;
use crate::user::{ApprovalStatus, PasswordHash, TeacherAccount, UserId};

/// 编程题库仓储：creator_id 始终来自可信会话，不能由客户端指定。
#[async_trait]
pub trait ProgrammingProblemRepository: Send + Sync {
    async fn create(
        &self,
        creator: &UserId,
        problem: &crate::programming::NewProgrammingProblem,
    ) -> DomainResult<i64>;
    async fn list_for_creator(
        &self,
        creator: &UserId,
        limit: i64,
    ) -> DomainResult<Vec<crate::programming::ProgrammingProblemSummary>>;
    async fn list_public(
        &self,
        limit: i64,
    ) -> DomainResult<Vec<crate::programming::ProgrammingProblemSummary>>;
    /// All private operations must include the authenticated owner in their SQL predicate.
    async fn find_owned(
        &self,
        creator: &UserId,
        id: &crate::programming::ProblemId,
    ) -> DomainResult<Option<crate::programming::ProgrammingProblemSummary>>;
    async fn update_owned(
        &self,
        creator: &UserId,
        id: &crate::programming::ProblemId,
        problem: &crate::programming::NewProgrammingProblem,
    ) -> DomainResult<bool>;
    async fn replace_test_cases(
        &self,
        creator: &UserId,
        id: &crate::programming::ProblemId,
        cases: &[crate::programming::ProgrammingTestCase],
    ) -> DomainResult<bool>;
    async fn list_test_cases_for_owner(
        &self,
        creator: &UserId,
        id: &crate::programming::ProblemId,
    ) -> DomainResult<Option<Vec<crate::programming::ProgrammingTestCase>>>;
    /// 仅返回本人题目被分配到的课程编号；非本人题目返回 `None`。
    async fn list_course_assignments_for_owner(
        &self,
        creator: &UserId,
        id: &crate::programming::ProblemId,
    ) -> DomainResult<Option<Vec<String>>>;
    /// Soft delete only; preserve references for subsequent submission/exam migrations.
    async fn archive_owned(
        &self,
        creator: &UserId,
        id: &crate::programming::ProblemId,
    ) -> DomainResult<bool>;
    async fn list_assigned_for_student(
        &self,
        student: &UserId,
    ) -> DomainResult<Vec<crate::programming::ProgrammingProblemSummary>>;
    async fn list_samples_for_student(
        &self,
        student: &UserId,
        id: &crate::programming::ProblemId,
    ) -> DomainResult<Option<Vec<crate::programming::ProgrammingSample>>>;
    async fn unassign_from_course(
        &self,
        teacher: &UserId,
        course_id: &str,
        id: &crate::programming::ProblemId,
    ) -> DomainResult<bool>;
    async fn assign_to_course(
        &self,
        teacher: &UserId,
        course_id: &str,
        id: &crate::programming::ProblemId,
    ) -> DomainResult<bool>;
    async fn map_roster_identity(
        &self,
        actor: &UserId,
        student: &UserId,
        roster_student_id: i64,
    ) -> DomainResult<()>;
    async fn roster_identity_exists(&self, student: &UserId) -> DomainResult<bool>;
    async fn unmap_roster_identity(&self, actor: &UserId, student: &UserId) -> DomainResult<bool>;
    /// Creates a pending submission and snapshots authorized judge cases atomically.
    async fn create_practice_submission(
        &self,
        student: &UserId,
        request: &crate::programming::NewProgrammingSubmission,
    ) -> DomainResult<crate::programming::ProgrammingSubmissionView>;
    async fn find_practice_submission(
        &self,
        student: &UserId,
        submission_id: i64,
    ) -> DomainResult<Option<crate::programming::ProgrammingSubmissionView>>;
}

/// 教师证书库仓储.
#[async_trait]
pub trait CertificateRepository: Send + Sync {
    async fn list_by_teacher(
        &self,
        teacher_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<TeacherCertificate>>;
    async fn find(&self, id: &str, teacher_id: &str) -> DomainResult<Option<TeacherCertificate>>;
    async fn insert(&self, cert: &TeacherCertificate) -> DomainResult<()>;
    /// 只改名称/分类；文件本身不重新上传。
    async fn update_meta(
        &self,
        id: &str,
        teacher_id: &str,
        title: &str,
        category: &str,
        updated_at: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<bool>;
    async fn delete(&self, id: &str, teacher_id: &str) -> DomainResult<bool>;
}

/// 教师建议仓储：教师提交、管理员查看与标记处理。
#[async_trait]
pub trait SuggestionRepository: Send + Sync {
    async fn insert(&self, s: &TeacherSuggestion) -> DomainResult<()>;
    async fn list_by_teacher(
        &self,
        teacher_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<TeacherSuggestion>>;
    async fn list_all(
        &self,
        status: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<TeacherSuggestion>>;
    /// 平台管理员通道：仅接收对象为大管理员的反馈（含历史建议）。
    async fn list_for_platform_admin(
        &self,
        status: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<TeacherSuggestion>>;
    /// 标记平台管理员已读，仅作用于其接收范围内的待处理反馈。
    async fn mark_platform_admin_read(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<u64>;
    async fn count_unread_for_platform_admin(&self) -> DomainResult<i64>;
    async fn find(&self, id: &str) -> DomainResult<Option<TeacherSuggestion>>;
    async fn update_status(
        &self,
        id: &str,
        status: &str,
        handled_at: Option<chrono::DateTime<chrono::Utc>>,
        updated_at: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<bool>;
    async fn count_by_teacher_status(&self, teacher_id: &str, status: &str) -> DomainResult<i64>;
    async fn count_by_status(&self, status: &str) -> DomainResult<i64>;
    async fn list_in_school(
        &self,
        school_id: &str,
        status: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<TeacherSuggestion>>;
    async fn count_pending_in_school(&self, school_id: &str) -> DomainResult<i64>;
    /// 学校管理员通道：仅本校且接收对象为小管理员的反馈。
    async fn list_for_school_admin(
        &self,
        school_id: &str,
        status: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<TeacherSuggestion>>;
    async fn mark_school_admin_read(
        &self,
        school_id: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<u64>;
    async fn count_unread_in_school(&self, school_id: &str) -> DomainResult<i64>;
    /// 状态变化时清除对应接收方已读状态；重新打开后重新进入未读统计。
    async fn clear_read_for_status(&self, id: &str) -> DomainResult<()>;
}

/// 登录会话仓储：一个用户可有多条在线会话。
///
/// 与 `TeacherRepository::set_active_session` 的区别：后者是单会话兼容字段，
/// 本仓储按 sid 独立管理每台设备，支持列表、远程下线与信任设备。
#[async_trait]
pub trait UserSessionRepository: Send + Sync {
    async fn insert(&self, session: &UserSession) -> DomainResult<()>;
    /// 只返回未吊销且未过期的会话。
    async fn find_active(
        &self,
        sid: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<Option<UserSession>>;
    /// 节流更新 last_seen_at：只有距上次活跃超过 `min_interval_secs` 才写库。
    async fn touch(
        &self,
        sid: &str,
        now: chrono::DateTime<chrono::Utc>,
        min_interval_secs: i64,
    ) -> DomainResult<()>;
    async fn list_active(&self, user_id: &UserId) -> DomainResult<Vec<UserSession>>;
    /// 管理员视图：可按用户过滤；`None` 表示全部在线会话。
    async fn list_active_all(
        &self,
        user_id: Option<&UserId>,
        limit: i64,
    ) -> DomainResult<Vec<UserSession>>;
    /// 吊销指定会话；返回是否真的改动了行（幂等）。
    async fn revoke(
        &self,
        sid: &str,
        user_id: &UserId,
        by: &str,
        reason: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<bool>;
    /// 管理员按 sid 强制下线，不需要预先知道 user_id。
    async fn revoke_by_sid(
        &self,
        sid: &str,
        by: &str,
        reason: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<bool>;
    /// 学校范围在线会话：通过 active 学校成员关系过滤，不限制学校人数。
    async fn list_active_in_school(
        &self,
        school_id: &str,
        user_id: Option<&UserId>,
        limit: i64,
    ) -> DomainResult<Vec<UserSession>>;

    /// 只下线指定学校在线的教师和学生；数据库再次限制 user_id 集合。
    async fn revoke_by_sid_in_school(
        &self,
        sid: &str,
        school_id: &str,
        by: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<bool>;
    /// 保留 `keep_sid`，其余全部下线；返回下线条数。
    async fn revoke_others(
        &self,
        user_id: &UserId,
        keep_sid: &str,
        reason: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<u64>;
    /// 改密/重置后全量下线。
    async fn revoke_all(
        &self,
        user_id: &UserId,
        by: &str,
        reason: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<u64>;
    async fn set_trusted(
        &self,
        sid: &str,
        user_id: &UserId,
        until: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<bool>;
    async fn count_active(
        &self,
        user_id: &UserId,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<i64>;
}

/// 教师账号仓储（对应既有 user 表）。
#[async_trait]
pub trait TeacherRepository: Send + Sync {
    async fn find_by_id(&self, id: &UserId) -> DomainResult<Option<TeacherAccount>>;
    /// 学生登录：按 active 学校 + 业务学号解析显式绑定的有效平台学生账号。
    /// 不得把学号当作全局 user_id，也不得回退到其他学校的同名同号账号。
    async fn find_student_by_school_and_no(
        &self,
        school_id: &str,
        student_no: &str,
    ) -> DomainResult<Option<TeacherAccount>>;
    /// 教师登录：所选学校必须 active，账号必须是该校 active teacher 成员。
    /// 学校选择是登录准入条件，不创建会话级学校身份，也不替代接口级租户校验。
    async fn is_active_teacher_member(
        &self,
        school_id: &str,
        user_id: &UserId,
    ) -> DomainResult<bool>;
    async fn insert(&self, account: &TeacherAccount) -> DomainResult<()>;
    /// 登录时把老 BCrypt 口令透明升级为国密 SM3 用
    async fn update_password(&self, id: &UserId, hash: &PasswordHash) -> DomainResult<()>;
    /// 用户主动改密：写入新哈希，递增 pwd_version，清失败计数/锁定，取消强制改密标记
    async fn change_password(&self, id: &UserId, hash: &PasswordHash) -> DomainResult<()>;
    /// 退出登录 / 吊销：把在线会话置吊销标记，使所有旧 token（含遗留空 sid）失效
    async fn revoke_sessions(&self, id: &UserId) -> DomainResult<()>;
    /// 按邮箱找账号（邮箱绑定/重置用）
    async fn find_by_email(&self, email: &str) -> DomainResult<Option<TeacherAccount>>;
    /// 绑定邮箱并标记已验证
    async fn set_email(&self, id: &UserId, email: &str) -> DomainResult<()>;
    /// 写入一条邮箱验证码（哈希存储）
    async fn create_email_code(
        &self,
        email: &str,
        purpose: &str,
        code_hash: &str,
        expires_at: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<()>;
    /// 最近一次发码时间（ resend 冷却用）
    async fn last_email_code_at(
        &self,
        email: &str,
        purpose: &str,
    ) -> DomainResult<Option<chrono::DateTime<chrono::Utc>>>;
    /// 校验并一次性消费验证码（未用+未过期+哈希匹配）；返回是否成功
    async fn consume_email_code(
        &self,
        email: &str,
        purpose: &str,
        code_hash: &str,
    ) -> DomainResult<bool>;
    /// 记一次校验失败：tries+1，错满 5 次烧毁该码（防 6 位码爆破）
    async fn note_email_code_failure(&self, email: &str, purpose: &str) -> DomainResult<()>;
    /// 管理员：列出待审核的教师账号
    async fn list_pending_teachers(&self, limit: i64) -> DomainResult<Vec<TeacherAccount>>;
    /// 已审批通过的教师名录（课程转让选接收方用）
    async fn list_approved(&self, limit: i64) -> DomainResult<Vec<TeacherAccount>>;
    /// 管理员：设置审批结果（APPROVED / REJECTED）
    async fn set_approval(&self, id: &UserId, status: ApprovalStatus) -> DomainResult<()>;
    /// 口令错误：失败次数 +1，达到 `max_fails` 时把账号锁到 `now + lock_minutes`。
    /// 计数与锁定直接复用 `user.pwd_fail_count` / `user.locked_until`（与 Java 侧同一套）。
    async fn mark_login_failure(
        &self,
        id: &UserId,
        max_fails: i32,
        lock_minutes: i64,
    ) -> DomainResult<()>;
    /// 登录成功：清空失败次数与锁定时间
    async fn clear_login_failure(&self, id: &UserId) -> DomainResult<()>;
    /// 登录成功：写入当前唯一在线会话，覆盖旧设备
    async fn set_active_session(&self, id: &UserId, session_id: &str) -> DomainResult<()>;
    /// 退出登录：仅当兼容字段仍指向该 sid 时清空，避免影响其他在线设备
    async fn clear_active_session(&self, id: &UserId, session_id: &str) -> DomainResult<()>;
}

/// 课程仓储。
#[async_trait]
pub trait CourseRepository: Send + Sync {
    /// 某个教师自己开的课（含未公开的）。
    async fn list_by_teacher(&self, teacher: &UserId) -> DomainResult<Vec<Course>>;
    /// 学生能看到的课（visible = true）。
    async fn list_public(&self) -> DomainResult<Vec<Course>>;
    async fn find(&self, id: &CourseId) -> DomainResult<Option<Course>>;
    async fn insert(&self, course: &Course) -> DomainResult<()>;
    async fn update(&self, course: &Course) -> DomainResult<()>;
    /// 课程转让审批通过后变更归属
    async fn set_owner(&self, course: &CourseId, teacher: &UserId) -> DomainResult<()>;
    /// 删除课程：同一事务里清掉它下面的讨论、点赞、作答、上课会话、课件、课时、文件记录。
    async fn delete(&self, course: &CourseId) -> DomainResult<()>;
    /// 某教师名下所有课程的用量统计（课时数 / 参与学生数 / 最近上课时间）
    async fn stats_by_teacher(
        &self,
        teacher: &UserId,
    ) -> DomainResult<std::collections::HashMap<String, CourseStat>>;
}

/// 课程转让仓储。
#[async_trait]
pub trait TransferRepository: Send + Sync {
    async fn insert(&self, t: &crate::transfer::CourseTransfer) -> DomainResult<()>;
    async fn find(&self, id: &str) -> DomainResult<Option<crate::transfer::CourseTransfer>>;
    /// 某课程是否已有待审转让
    async fn pending_for_course(&self, course_id: &str) -> DomainResult<bool>;
    /// 教师相关（转出 + 转入）
    async fn list_by_teacher(
        &self,
        teacher_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<crate::transfer::CourseTransfer>>;
    /// status 为 None 取全部
    async fn list_by_status(
        &self,
        status: Option<crate::transfer::TransferStatus>,
        limit: i64,
    ) -> DomainResult<Vec<crate::transfer::CourseTransfer>>;
    /// 只列出转入、转出教师均为目标学校有效教师成员的转让；先按学校过滤再截断。
    async fn list_by_school(
        &self,
        school_id: &str,
        status: Option<crate::transfer::TransferStatus>,
        limit: i64,
    ) -> DomainResult<Vec<crate::transfer::CourseTransfer>>;
    async fn set_status(
        &self,
        id: &str,
        status: crate::transfer::TransferStatus,
        reviewer: &str,
        note: &str,
    ) -> DomainResult<()>;
    /// 原子批准：锁定待审申请与课程，条件更新 owner 和申请状态并同事务提交。
    async fn approve_and_transfer(
        &self,
        transfer_id: &str,
        expected_from: &str,
        to_teacher: &str,
        reviewer: &str,
        note: &str,
    ) -> DomainResult<()>;
}

/// 课件仓储。
#[async_trait]
pub trait CourseFileRepository: Send + Sync {
    async fn list_by_course(
        &self,
        course: &CourseId,
        only_visible: bool,
    ) -> DomainResult<Vec<CourseFile>>;
    async fn find(&self, id: &str) -> DomainResult<Option<CourseFile>>;
    /// 按文件 ID 批量读取元信息；结果不保证与输入顺序一致。
    async fn find_by_ids(&self, ids: &[String]) -> DomainResult<Vec<CourseFile>>;
    async fn insert(&self, file: &CourseFile) -> DomainResult<()>;
    /// 覆盖 HTML 课件源码后更新文件路径、大小与指纹。
    async fn update_content(&self, file: &CourseFile) -> DomainResult<()>;
    async fn set_visible(&self, id: &str, visible: bool) -> DomainResult<()>;
    async fn delete(&self, id: &str) -> DomainResult<()>;
    /// 同一课程内是否已有相同内容（返回可复用的相对路径）
    async fn find_by_sha(
        &self,
        course: &CourseId,
        sha256: &str,
    ) -> DomainResult<Option<CourseFile>>;
    /// 同一相对路径还被多少个文件引用（用于安全删除磁盘文件）
    async fn count_by_path(&self, path: &str) -> DomainResult<i64>;
    /// 某教师所有课程文件的总逻辑大小（上传配额用）
    async fn total_size_by_teacher(&self, teacher_id: &str) -> DomainResult<i64>;
}

/// 教师课表仓储：每位教师一份，后上传覆盖前一份。
#[async_trait]
pub trait ScheduleRepository: Send + Sync {
    async fn find_by_teacher(&self, teacher_id: &str) -> DomainResult<Option<TeacherSchedule>>;
    async fn save(&self, schedule: &TeacherSchedule) -> DomainResult<()>;
    async fn delete(&self, teacher_id: &str) -> DomainResult<()>;
}

/// 教师端界面主题仓储：一位教师一份背景设置。
#[async_trait]
pub trait ThemeRepository: Send + Sync {
    async fn find_by_teacher(&self, teacher_id: &str) -> DomainResult<Option<TeacherTheme>>;
    async fn save(&self, theme: &TeacherTheme) -> DomainResult<()>;
    async fn delete(&self, teacher_id: &str) -> DomainResult<()>;
}

/// 课时仓储。
#[async_trait]
pub trait LessonRepository: Send + Sync {
    async fn list_by_course(
        &self,
        course: &CourseId,
        only_visible: bool,
    ) -> DomainResult<Vec<Lesson>>;
    async fn find(&self, id: &str) -> DomainResult<Option<Lesson>>;
    async fn insert(&self, lesson: &Lesson) -> DomainResult<()>;
    async fn update(&self, lesson: &Lesson) -> DomainResult<()>;
    async fn delete(&self, id: &str) -> DomainResult<()>;
    async fn next_sort(&self, course: &CourseId) -> DomainResult<i32>;
}

/// 课件条目仓储（页面型 + 文件型）。
#[async_trait]
pub trait MaterialRepository: Send + Sync {
    async fn list_by_course(
        &self,
        course: &CourseId,
        only_visible: bool,
    ) -> DomainResult<Vec<Material>>;
    async fn list_by_lesson(&self, lesson_id: &str) -> DomainResult<Vec<Material>>;
    async fn find(&self, id: &str) -> DomainResult<Option<Material>>;
    async fn insert(&self, m: &Material) -> DomainResult<()>;
    async fn update(&self, m: &Material) -> DomainResult<()>;
    async fn delete(&self, id: &str) -> DomainResult<()>;
    async fn next_sort(&self, course: &CourseId, lesson_id: Option<&str>) -> DomainResult<i32>;
    async fn clear_lesson(&self, lesson_id: &str) -> DomainResult<()>;
}

/// 上课会话仓储。
#[async_trait]
pub trait SessionRepository: Send + Sync {
    /// 这门课“当前有效”的上课会话。
    ///
    /// 注意：只认开启时长在存活窗口内的 LIVE 记录。教师关掉浏览器、断网或断电后，
    /// 记录会永远停在 LIVE，学生端就会一直显示“正在上课”，所以超窗的一律不算。
    async fn active_by_course(&self, course: &CourseId) -> DomainResult<Option<LiveSession>>;
    async fn find(&self, id: &str) -> DomainResult<Option<LiveSession>>;
    async fn insert(&self, s: &LiveSession) -> DomainResult<()>;
    async fn update(&self, s: &LiveSession) -> DomainResult<()>;
    async fn end_all(&self, course: &CourseId, teacher: &UserId) -> DomainResult<()>;
    async fn list_recent(&self, course: &CourseId, limit: i64) -> DomainResult<Vec<LiveSession>>;
    /// 把超过存活窗口还挂在 LIVE 的僵尸会话真正置为 ENDED，返回涉及的课程 id。
    /// 调用方需要据此递增这些课的版本号，否则只会收到“未变化”，学生端一直停在上一屏。
    async fn expire_stale(&self) -> DomainResult<Vec<String>>;
    /// 教师端轮询时续期心跳（内部按最小间隔节流，不是每次都写库）。
    async fn touch(&self, session_id: &str) -> DomainResult<()>;
}

/// 课堂课件作答仓储。
#[async_trait]
pub trait DeckAnswerRepository: Send + Sync {
    /// 同一学生同一题覆盖为最新一次作答
    async fn upsert(&self, rows: &[DeckAnswer]) -> DomainResult<()>;
    /// 首答原子写入：唯一键已存在时不覆盖，防止并发首答互相改写。
    async fn insert_if_absent(&self, rows: &[DeckAnswer]) -> DomainResult<()>;
    /// 某份课件的全部作答（按学生、题目排序）
    async fn list_by_material(&self, material_id: &str) -> DomainResult<Vec<DeckAnswer>>;
    /// 多份课件的 SQL 聚合行（按课件、学生、题目分组），供看板/成长曲线使用。
    async fn list_stats_by_materials(
        &self,
        material_ids: &[String],
    ) -> DomainResult<Vec<DeckAnswerAggregate>>;
    /// 某份课件下某个学生的作答（学生复习时回显自己填过的答案）
    async fn list_by_material_student(
        &self,
        material_id: &str,
        student_key: &str,
    ) -> DomainResult<Vec<DeckAnswer>>;
    /// 删除某份课件的全部作答（删课件时级联清理，避免孤儿统计行）
    async fn delete_by_material(&self, material_id: &str) -> DomainResult<u64>;
}

/// 课程学生名单仓储（教师粘贴维护，看板据此算未提交/缺勤）。
#[async_trait]
pub trait RosterRepository: Send + Sync {
    async fn list(&self, course: &CourseId) -> DomainResult<Vec<crate::deck::RosterStudent>>;
    /// 课程名单明细：返回 (学生, 来源)。来源 `class_member` 为关联教学班自动汇总的在册成员，
    /// 其余（如 `exception`）为教师手工维护的课程例外名单。
    async fn entries(
        &self,
        course: &CourseId,
    ) -> DomainResult<Vec<(crate::deck::RosterStudent, String)>>;
    /// 当前登录平台账号在指定课程、指定教学班中的在册身份；只认显式账号映射。
    async fn class_student_key(
        &self,
        course: &CourseId,
        class_id: &str,
        platform_user_id: &str,
    ) -> DomainResult<Option<String>>;
    /// 整份替换：先删后插，保持教师粘贴的顺序
    async fn replace(
        &self,
        course: &CourseId,
        students: &[crate::deck::RosterStudent],
    ) -> DomainResult<()>;
}

/// 全校学生名册仓储（学号+入学年份+班级唯一）。
#[async_trait]
pub trait StudentRepository: Send + Sync {
    /// 批量入库：同键覆盖姓名，并按 owner 自动建班/绑定班级，返回写入/更新行数
    async fn upsert_many(
        &self,
        rows: &[crate::student::StudentRow],
        owner: Option<&str>,
    ) -> DomainResult<u64>;
    /// 批量入库并绑定到指定班级（管理员按班级重调成员用）
    async fn upsert_many_bound(
        &self,
        rows: &[crate::student::StudentRow],
        class_id: &str,
    ) -> DomainResult<u64>;
    /// 管理员浏览：关键词匹配学号/姓名/班级，返回总数与当前页
    async fn list(
        &self,
        keyword: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<(i64, Vec<crate::student::Student>)>;
    /// 按主键删除（管理员纠错用）
    async fn delete(&self, ids: &[i64]) -> DomainResult<u64>;

    /// 学校隔离导入：学号唯一性在学校内生效，班级也在该校内取建。
    async fn upsert_many_for_school(
        &self,
        school_id: &str,
        rows: &[crate::student::StudentRow],
        owner: Option<&str>,
    ) -> DomainResult<u64>;
    /// 小管理员本校学生库；不能退回全局 list。
    async fn list_in_school(
        &self,
        school_id: &str,
        keyword: &str,
        limit: i64,
        offset: i64,
    ) -> DomainResult<(i64, Vec<crate::student::Student>)>;
    /// 仅删除本校学生；返回实际删除行数。
    async fn delete_in_school(&self, school_id: &str, ids: &[i64]) -> DomainResult<u64>;

    /// 管理员跨校筛选导出：学校、入学年份、班级均为可选条件。
    /// 一次最多返回 5000 行，超出时拒绝，避免导出拖垮数据库。
    async fn export_students(
        &self,
        school_id: Option<&str>,
        enrollment_year: Option<i32>,
        class_id: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<crate::student::Student>>;

    /// 小管理员本校筛选导出：学校参数必须与授权学校一致。
    async fn export_students_in_school(
        &self,
        school_id: &str,
        enrollment_year: Option<i32>,
        class_id: Option<&str>,
        limit: i64,
    ) -> DomainResult<Vec<crate::student::Student>>;

    /// 按主键读取学生，避免为单个申请扫描整校名册。
    async fn find_student(&self, id: i64) -> DomainResult<Option<crate::student::Student>>;

    /// 学校内按业务学号精确查找，避免跨校同号歧义。
    async fn find_student_by_no(
        &self,
        school_id: &str,
        student_no: &str,
    ) -> DomainResult<Option<crate::student::Student>>;

    /// 创建留级申请：同一学生只能有一个 PENDING 申请。
    async fn create_retention_application(
        &self,
        application: &crate::student::RetentionApplication,
    ) -> DomainResult<i64>;

    /// 教师查看自己的留级申请。
    async fn list_retention_by_applicant(
        &self,
        applicant_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<crate::student::RetentionApplication>>;

    /// 小管理员查看本校留级申请。
    async fn list_retention_by_school(
        &self,
        school_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<crate::student::RetentionApplication>>;

    /// 按主键读取单条留级申请。
    async fn find_retention_application(
        &self,
        id: i64,
    ) -> DomainResult<Option<crate::student::RetentionApplication>>;

    /// 管理员查看全部留级申请。
    async fn list_retention_all(
        &self,
        limit: i64,
    ) -> DomainResult<Vec<crate::student::RetentionApplication>>;

    /// 原子审批留级申请：锁申请，更新学生当前届别和行政班，保留历史成员关系。
    /// 拒绝时只更新申请状态，不修改学生。
    async fn review_retention_application(
        &self,
        application_id: i64,
        reviewer_id: &str,
        reviewer_name: &str,
        approve: bool,
        review_note: &str,
    ) -> DomainResult<crate::student::RetentionApplication>;
}

/// 班级仓储：一年有效期，到期自动解绑。
#[async_trait]
pub trait ClassRepository: Send + Sync {
    /// owner 为 Some 时只列该科任老师的班级；None 列全部（管理员）
    async fn list(&self, owner: Option<&str>) -> DomainResult<Vec<crate::class::SchoolClass>>;
    /// 某门课程已挂的教学班（课程归属由 owner 校验；班级本身可以是同校任一活跃班级）
    async fn list_for_course(
        &self,
        course_id: &str,
        owner: &str,
    ) -> DomainResult<Vec<crate::class::SchoolClass>>;
    /// 把同校（或本人名下）的活跃班级挂到自己的课程；重复挂载幂等
    async fn link_course(&self, course_id: &str, class_id: &str, owner: &str) -> DomainResult<()>;
    /// 从课程移出一个教学班（课程归属校验同 link_course）
    async fn unlink_course(&self, course_id: &str, class_id: &str, owner: &str)
        -> DomainResult<()>;
    async fn find(&self, id: &str) -> DomainResult<Option<crate::class::SchoolClass>>;
    /// 取/建一个活跃班级（同名同年同 owner），有效期一年；返回班级 id
    async fn ensure_active(
        &self,
        class_name: &str,
        enrollment_year: i32,
        owner: Option<&str>,
    ) -> DomainResult<String>;
    /// 清扫到期班级：置 expired 并解绑其学生；返回 (过期班级数, 解绑学生数)
    async fn sweep_expired(&self) -> DomainResult<(u64, u64)>;

    async fn list_in_school(
        &self,
        school_id: &str,
        owner: Option<&str>,
    ) -> DomainResult<Vec<crate::class::SchoolClass>>;

    /// 某教师担任班主任的班级（head_teacher_id 推导，不另设重复标记）
    async fn list_by_head_teacher(
        &self,
        teacher_id: &str,
    ) -> DomainResult<Vec<crate::class::SchoolClass>>;

    /// 指派/取消班主任（head_teacher_id 为 None 表示取消）；返回是否命中活跃班级
    async fn set_head_teacher(
        &self,
        class_id: &str,
        head_teacher_id: Option<&str>,
    ) -> DomainResult<bool>;

    /// 某校可被指派为班主任的在职教师（user_school_member + teacher 角色 + APPROVED）
    async fn list_school_teachers(
        &self,
        school_id: &str,
    ) -> DomainResult<Vec<crate::class::TeacherBrief>>;
}

/// 学生名册导入批次仓储。
#[async_trait]
pub trait StudentImportRepository: Send + Sync {
    async fn insert(&self, batch: &crate::student::ImportBatch) -> DomainResult<()>;
    async fn find(&self, id: &str) -> DomainResult<Option<crate::student::ImportBatch>>;
    async fn list_by_teacher(
        &self,
        teacher_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<crate::student::ImportBatch>>;
    /// status 为 None 时取全部
    async fn list_by_status(
        &self,
        status: Option<crate::student::ImportStatus>,
        limit: i64,
    ) -> DomainResult<Vec<crate::student::ImportBatch>>;
    /// 学校小管理员只读本校批次，避免跨校审批/查看。
    async fn list_by_school(
        &self,
        school_id: &str,
        status: Option<crate::student::ImportStatus>,
        limit: i64,
    ) -> DomainResult<Vec<crate::student::ImportBatch>>;
    async fn set_status(
        &self,
        id: &str,
        status: crate::student::ImportStatus,
        reviewer: &str,
        note: &str,
    ) -> DomainResult<()>;
    async fn delete(&self, id: &str) -> DomainResult<()>;
}

/// AI 解题分析配置仓储（全站单行配置）。
#[async_trait]
pub trait AiConfigRepository: Send + Sync {
    async fn load(&self) -> DomainResult<Option<crate::ai::AiConfig>>;
    async fn save(&self, cfg: &crate::ai::AiConfig) -> DomainResult<()>;
}

/// 教师个人 AI / 本地 Agent 配置仓储（一位教师一行）。
#[async_trait]
pub trait TeacherAiConfigRepository: Send + Sync {
    async fn load(&self, teacher_id: &str) -> DomainResult<Option<crate::ai::TeacherAiConfig>>;
    async fn save(&self, cfg: &crate::ai::TeacherAiConfig, teacher_id: &str) -> DomainResult<()>;
}

/// 上网控制配置与规则仓储。
#[async_trait]
pub trait NetworkControlRepository: Send + Sync {
    async fn load_config(
        &self,
        teacher_id: &str,
    ) -> DomainResult<Option<crate::network::NetworkControlConfig>>;
    async fn save_config(
        &self,
        teacher_id: &str,
        cfg: &crate::network::NetworkControlConfig,
        device_key_hash: &str,
    ) -> DomainResult<()>;
    /// 设备侧按密钥指纹反查所属教师，返回 (teacher_id, config)。
    /// config.device_key 不回填明文。
    async fn find_config_by_key_hash(
        &self,
        device_key_hash: &str,
    ) -> DomainResult<Option<(String, crate::network::NetworkControlConfig)>>;
    async fn insert_rules(&self, rules: &[crate::network::NetworkAccessRule]) -> DomainResult<()>;
    async fn list_rules(
        &self,
        teacher_id: &str,
        limit: i64,
    ) -> DomainResult<Vec<crate::network::NetworkAccessRule>>;
    async fn list_active_rules(
        &self,
        teacher_id: &str,
        now: chrono::DateTime<chrono::Utc>,
        limit: i64,
    ) -> DomainResult<Vec<crate::network::NetworkAccessRule>>;
    async fn revoke_rule(
        &self,
        id: &str,
        teacher_id: &str,
        at: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<bool>;
}

/// 课程讨论区消息仓储。
#[async_trait]
pub trait DiscussionRepository: Send + Sync {
    /// 按课程取最近的消息（时间正序返回，便于直接渲染）
    async fn list_by_course(
        &self,
        course: &CourseId,
        limit: i64,
    ) -> DomainResult<Vec<crate::discussion::DiscussionMessage>>;
    /// 落库并回填自增 id
    async fn insert(&self, msg: &crate::discussion::DiscussionMessage) -> DomainResult<i64>;

    /// 每条消息的总赞数（message_id, count），一次查完
    async fn like_counts(&self, course: &CourseId) -> DomainResult<Vec<(i64, i64)>>;

    /// 某学生在本课程点赞过的消息 id 列表
    async fn liked_ids(&self, course: &CourseId, student_key: &str) -> DomainResult<Vec<i64>>;

    /// 点赞 / 取消点赞，返回操作后这条消息的总赞数（幂等：重复点赞不叠加）
    async fn set_like(
        &self,
        course: &CourseId,
        message_id: i64,
        student_key: &str,
        liked: bool,
    ) -> DomainResult<i64>;

    /// 这条消息是否属于该课程（防跨课程点赞）
    async fn exists(&self, course: &CourseId, message_id: i64) -> DomainResult<bool>;

    /// 删除一条发言（同时清掉它的点赞）
    async fn delete_message(&self, course: &CourseId, message_id: i64) -> DomainResult<()>;
}

/// 考试仓储。
#[async_trait]
pub trait ExamRepository: Send + Sync {
    async fn insert(&self, exam: &crate::exam::Exam) -> DomainResult<()>;
    async fn update(&self, exam: &crate::exam::Exam) -> DomainResult<()>;
    async fn find(&self, id: &str) -> DomainResult<Option<crate::exam::Exam>>;
    async fn list_by_course(&self, course_id: &str) -> DomainResult<Vec<crate::exam::Exam>>;
    async fn delete(&self, id: &str) -> DomainResult<()>;
}

/// 考试提交仓储（一人一场一条）。
#[async_trait]
pub trait ExamSubmissionRepository: Send + Sync {
    async fn insert(&self, sub: &crate::exam::ExamSubmission) -> DomainResult<()>;
    async fn find(&self, id: &str) -> DomainResult<Option<crate::exam::ExamSubmission>>;
    async fn find_by_exam_student(
        &self,
        exam_id: &str,
        student_key: &str,
    ) -> DomainResult<Option<crate::exam::ExamSubmission>>;
    /// 批量读取某学生在指定考试中的提交，用于学生考试列表避免逐场查询。
    async fn find_by_exams_student(
        &self,
        exam_ids: &[String],
        student_key: &str,
    ) -> DomainResult<std::collections::HashMap<String, crate::exam::ExamSubmission>>;
    async fn update_submit(&self, sub: &crate::exam::ExamSubmission) -> DomainResult<bool>;
    /// 交卷判分后写入逐题结果（先清后写，幂等）；供错题本与成绩分析引用。
    async fn replace_question_results(
        &self,
        submission_id: &str,
        exam_id: &str,
        student_key: &str,
        rows: &[crate::exam::ExamQuestionResult],
    ) -> DomainResult<()>;
    /// 保存作答草稿；expected_version 与当前版本不一致时返回 false，避免旧请求覆盖新答案。
    async fn save_draft(
        &self,
        sub: &crate::exam::ExamSubmission,
        expected_version: i64,
    ) -> DomainResult<bool>;
    /// 截止时间已到、未交卷且草稿非空的提交，供后台巡检自动判分。
    async fn list_expired_drafts(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        limit: u32,
    ) -> DomainResult<Vec<crate::exam::ExamSubmission>>;
    async fn list_by_exam(&self, exam_id: &str) -> DomainResult<Vec<crate::exam::ExamSubmission>>;
    /// 仅返回每场考试的已交卷人数，供教师考试列表批量统计，避免逐场读取全部提交明细。
    async fn count_submitted_by_exams(
        &self,
        exam_ids: &[String],
    ) -> DomainResult<std::collections::HashMap<String, i64>>;
    async fn delete_by_exam(&self, exam_id: &str) -> DomainResult<u64>;
}

/// 错题本仓储：自动入本（幂等，不复活已移除）与学生自录、列表、移除。
#[async_trait]
pub trait WrongQuestionRepository: Send + Sync {
    /// 自动入本：按 (student_key, source, source_id, question_id) 去重；
    /// 已存在的刷新题干/答案快照与最近作答，但 **不改 status**（学生移除后不复活）。
    async fn upsert_auto(
        &self,
        rows: &[crate::wrong_question::NewWrongQuestion],
    ) -> DomainResult<u64>;
    /// 学生本人当前在册的错题（status=active），可按课程过滤；按最近写入倒序。
    async fn list_active(
        &self,
        student_key: &str,
        course_id: Option<&str>,
    ) -> DomainResult<Vec<crate::wrong_question::WrongQuestion>>;
    /// 学生自主录入：返回新行 id。
    async fn insert_manual(
        &self,
        row: &crate::wrong_question::NewWrongQuestion,
    ) -> DomainResult<i64>;
    /// 学生移除自己的错题（标记 removed）；返回是否命中一条 active 记录。
    async fn mark_removed(&self, student_key: &str, id: i64) -> DomainResult<bool>;
}

/// 成绩台账仓储：在线考试与线下导入统一事实源。
#[async_trait]
pub trait GradeRepository: Send + Sync {
    /// 批量写入/覆盖：唯一键 (source, source_ref, student_key)，重导同批次覆盖旧分数。
    async fn upsert_many(&self, rows: &[crate::grade::NewGradeRecord]) -> DomainResult<u64>;
    /// 条件查询（各字段为空则不过滤）；按 exam_date、id 升序返回，最多 filter.limit 行。
    async fn list(
        &self,
        filter: &crate::grade::GradeFilter,
    ) -> DomainResult<Vec<crate::grade::GradeRecord>>;
    /// 在线考试写台账时，从课程关联班级解析学生所在行政班快照（优先行政班）。
    async fn resolve_course_student_class(
        &self,
        course_id: &str,
        student_key: &str,
    ) -> DomainResult<Option<crate::grade::StudentClassSnapshot>>;
}
