use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::{
    error::{DomainError, DomainResult},
    programming::{
        NewProgrammingProblem, NewProgrammingSubmission, ProblemId, ProgrammingCaseResult,
        ProgrammingProblemSummary, ProgrammingSample, ProgrammingSubmissionView,
        ProgrammingTestCase,
    },
    repository::ProgrammingProblemRepository,
    user::UserId,
};
use sha2::{Digest, Sha256};
use sqlx::{MySqlPool, Row};

/// 提交用例表结构模式。
/// - Legacy：当前 3306/web2 的双表（judge_case 冻结快照 + submission_case 判题结果）。
/// - Unified：baseline_v2 单表 programming_submission_case，
///   提交时写入快照（expected_score + status=NULL），判题后原地回写结果。
///
/// 默认 Legacy，保证生产行为不变；切到 baseline_v2 时由启动配置显式注入 Unified。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmissionCaseSchema {
    Legacy,
    Unified,
}

pub struct MySqlProgrammingProblemRepository {
    pool: MySqlPool,
    case_schema: SubmissionCaseSchema,
}
impl MySqlProgrammingProblemRepository {
    /// 默认双表模式，保持既有调用点（含生产 3306）行为不变。
    pub fn new(pool: MySqlPool) -> Self {
        Self {
            pool,
            case_schema: SubmissionCaseSchema::Legacy,
        }
    }

    /// 供 baseline_v2 显式选择单表模式；启动配置负责在隔离验证通过后注入。
    pub fn new_with_schema(pool: MySqlPool, schema: SubmissionCaseSchema) -> Self {
        Self {
            pool,
            case_schema: schema,
        }
    }

    fn err(e: sqlx::Error) -> DomainError {
        tracing::error!("Programming problem repository failed: {e}");
        DomainError::internal("编程题库操作失败")
    }
}

fn map_row(row: sqlx::mysql::MySqlRow) -> DomainResult<ProgrammingProblemSummary> {
    let id: i64 = row
        .try_get("problem_id")
        .map_err(MySqlProgrammingProblemRepository::err)?;
    let creator: String = row
        .try_get("creator_id")
        .map_err(MySqlProgrammingProblemRepository::err)?;
    let created: NaiveDateTime = row
        .try_get("create_time")
        .map_err(MySqlProgrammingProblemRepository::err)?;
    Ok(ProgrammingProblemSummary {
        id: ProblemId::new(id)?,
        title: row
            .try_get("title")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        description: row
            .try_get("description")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        difficulty: row
            .try_get("difficulty")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        time_limit_ms: row
            .try_get("time_limit")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        memory_limit_mb: row
            .try_get("memory_limit")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        language_key: row
            .try_get("language")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        creator_id: UserId::new(&creator)?,
        created_at: DateTime::<Utc>::from_naive_utc_and_offset(created, Utc),
        course_id: None,
    })
}

fn map_case(row: sqlx::mysql::MySqlRow) -> DomainResult<ProgrammingTestCase> {
    Ok(ProgrammingTestCase {
        input: String::from_utf8(
            row.try_get::<Vec<u8>, _>("input_data")
                .map_err(MySqlProgrammingProblemRepository::err)?,
        )
        .map_err(|_| DomainError::internal("测试输入不是有效 UTF-8"))?,
        expected_output: String::from_utf8(
            row.try_get::<Vec<u8>, _>("expected_output")
                .map_err(MySqlProgrammingProblemRepository::err)?,
        )
        .map_err(|_| DomainError::internal("测试输出不是有效 UTF-8"))?,
        score: row
            .try_get("score")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        is_sample: row
            .try_get("is_sample")
            .map_err(MySqlProgrammingProblemRepository::err)?,
    })
}

fn map_submission(row: sqlx::mysql::MySqlRow) -> DomainResult<ProgrammingSubmissionView> {
    let id: i64 = row
        .try_get("submission_id")
        .map_err(MySqlProgrammingProblemRepository::err)?;
    let created: NaiveDateTime = row
        .try_get("created_at")
        .map_err(MySqlProgrammingProblemRepository::err)?;
    Ok(ProgrammingSubmissionView {
        submission_id: id,
        problem_id: row
            .try_get("problem_id")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        course_id: row
            .try_get("course_id")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        language_key: row
            .try_get("language_key")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        status: row
            .try_get("status")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        score: row
            .try_get("score")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        total: row
            .try_get("total_score")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        created_at: DateTime::<Utc>::from_naive_utc_and_offset(created, Utc),
        compile_log: row
            .try_get("compile_log")
            .map_err(MySqlProgrammingProblemRepository::err)?,
        cases: Vec::new(),
    })
}

#[async_trait]
impl ProgrammingProblemRepository for MySqlProgrammingProblemRepository {
    async fn create_practice_submission(
        &self,
        student: &UserId,
        request: &NewProgrammingSubmission,
    ) -> DomainResult<ProgrammingSubmissionView> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        // Serialize submissions for this identity: quota and retry-key checks share the transaction.
        let identity: Option<i64> = sqlx::query_scalar("SELECT roster_student_id FROM platform_student_roster_identity WHERE platform_user_id=? FOR UPDATE")
            .bind(student.as_str()).fetch_optional(&mut *tx).await.map_err(Self::err)?;
        if identity.is_none() {
            return Err(DomainError::Forbidden);
        }
        let allowed = sqlx::query("SELECT p.problem_id,p.language_key,p.time_limit_ms,p.memory_limit_mb FROM programming_problem p JOIN programming_course_assignment a ON a.problem_id=p.problem_id JOIN course c ON c.course_id=a.course_id JOIN course_class cc ON cc.course_id=c.course_id JOIN class_member cm ON cm.class_id=cc.class_id AND cm.status='active' JOIN student s ON s.id=cm.student_id AND s.id=(SELECT roster_student_id FROM platform_student_roster_identity WHERE platform_user_id=? LIMIT 1) JOIN school_class sc ON sc.id=cc.class_id AND sc.status='active' AND sc.expires_at>CURRENT_TIMESTAMP WHERE c.course_id=? AND c.visible=1 AND c.subject='信息技术' AND p.problem_id=? AND p.archived_at IS NULL AND p.is_public=0 AND p.creator_id=c.teacher_id LIMIT 1 FOR SHARE")
            .bind(student.as_str()).bind(&request.course_id).bind(request.problem_id.get())
            .fetch_optional(&mut *tx).await.map_err(Self::err)?;
        let allowed = allowed.ok_or(DomainError::NotFound)?;
        let _required_language: String = allowed.try_get("language_key").map_err(Self::err)?;
        let _time_limit_ms: i32 = allowed.try_get("time_limit_ms").map_err(Self::err)?;
        let _memory_limit_mb: i32 = allowed.try_get("memory_limit_mb").map_err(Self::err)?;
        // 同一道题的测试数据与语言无关；学生可在 C++ / C / Python 间自由切换，
        // 语言合法性由领域层 NewProgrammingSubmission::validate 校验。
        let mut hasher = Sha256::new();
        hasher.update(request.problem_id.get().to_be_bytes());
        hasher.update(request.course_id.as_bytes());
        hasher.update(request.language_key.as_bytes());
        hasher.update(request.source_code.as_bytes());
        let fingerprint = hasher.finalize();
        let existing: Option<(i64, i64, String)> = sqlx::query_as("SELECT submission_id,problem_id,course_id FROM programming_submission WHERE student_id=? AND request_key=?")
            .bind(student.as_str()).bind(&request.request_key).fetch_optional(&mut *tx).await.map_err(Self::err)?;
        if existing.is_none() {
            let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM programming_submission WHERE student_id=? AND status IN ('QUEUED','RUNNING')")
                .bind(student.as_str()).fetch_one(&mut *tx).await.map_err(Self::err)?;
            if pending >= 5 {
                return Err(DomainError::conflict("最多允许 5 个待评测提交"));
            }
        }
        let result = if let Some((id, problem, course)) = &existing {
            if *problem != request.problem_id.get() || course != &request.course_id {
                return Err(DomainError::conflict("提交请求编号已用于其他题目或课程"));
            }
            sqlx::query("SELECT submission_id FROM programming_submission WHERE submission_id=? AND student_id=? FOR UPDATE")
                .bind(*id).bind(student.as_str()).fetch_one(&mut *tx).await.map_err(Self::err)?;
            *id
        } else {
            let result = sqlx::query("INSERT INTO programming_submission(student_id,problem_id,course_id,request_key,source_hash,language_key,source_code,time_limit_ms,memory_limit_mb,status,score,total_score) VALUES(?,?,?,?,?,?,?,?,?,'QUEUED',0,0)")
                .bind(student.as_str()).bind(request.problem_id.get()).bind(&request.course_id).bind(&request.request_key)
                .bind(fingerprint.as_slice()).bind(&request.language_key).bind(request.source_code.as_bytes())
                .bind(_time_limit_ms).bind(_memory_limit_mb)
                .execute(&mut *tx).await.map_err(Self::err)?;
            result.last_insert_id() as i64
        };
        let id = result;
        let saved_hash: Vec<u8> = sqlx::query_scalar(
            "SELECT source_hash FROM programming_submission WHERE submission_id=? AND student_id=?",
        )
        .bind(id)
        .bind(student.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(Self::err)?;
        if saved_hash.as_slice() != fingerprint.as_slice() {
            return Err(DomainError::conflict("提交请求编号已用于不同代码"));
        }
        if existing.is_none() {
            let snapshots = sqlx::query("SELECT tc.case_id,tc.input_data,tc.expected_output,tc.score FROM programming_test_case tc JOIN programming_problem p ON p.problem_id=tc.problem_id WHERE tc.problem_id=? AND p.archived_at IS NULL ORDER BY tc.case_id")
                .bind(request.problem_id.get()).fetch_all(&mut *tx).await.map_err(Self::err)?;
            if snapshots.is_empty() {
                return Err(DomainError::conflict("题目尚未配置测试点"));
            }
            for (index, case) in snapshots.iter().enumerate() {
                let input: Vec<u8> = case.try_get("input_data").map_err(Self::err)?;
                let output: Vec<u8> = case.try_get("expected_output").map_err(Self::err)?;
                let score: i32 = case.try_get("score").map_err(Self::err)?;
                match self.case_schema {
                    SubmissionCaseSchema::Legacy => {
                        sqlx::query("INSERT INTO programming_submission_judge_case(submission_id,case_no,input_data,expected_output,score) VALUES(?,?,?,?,?)")
                            .bind(id).bind(index as i32).bind(input).bind(output).bind(score)
                            .execute(&mut *tx).await.map_err(Self::err)?;
                    }
                    SubmissionCaseSchema::Unified => {
                        // 单表：快照与结果同址，status=NULL 表示尚未判题；满分列改名 expected_score。
                        // case_no 沿用现有从 0 开始的编号，worker 的 _to_rows 以 enumerate 索引对齐。
                        sqlx::query("INSERT INTO programming_submission_case(submission_id,case_no,input_data,expected_output,expected_score,status) VALUES(?,?,?,?,?,NULL)")
                            .bind(id).bind(index as i32).bind(input).bind(output).bind(score)
                            .execute(&mut *tx).await.map_err(Self::err)?;
                    }
                }
            }
            let total_sql = match self.case_schema {
                SubmissionCaseSchema::Legacy =>
                    "UPDATE programming_submission SET total_score=(SELECT COALESCE(SUM(score),0) FROM programming_submission_judge_case WHERE submission_id=?) WHERE submission_id=?",
                SubmissionCaseSchema::Unified =>
                    "UPDATE programming_submission SET total_score=(SELECT COALESCE(SUM(expected_score),0) FROM programming_submission_case WHERE submission_id=?) WHERE submission_id=?",
            };
            sqlx::query(total_sql)
                .bind(id)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(Self::err)?;
        }
        let row = sqlx::query("SELECT submission_id,problem_id,course_id,language_key,status,score,total_score,created_at,compile_log FROM programming_submission WHERE submission_id=? AND student_id=? FOR SHARE")
            .bind(id).bind(student.as_str()).fetch_one(&mut *tx).await.map_err(Self::err)?;
        let view = map_submission(row)?;
        tx.commit().await.map_err(Self::err)?;
        Ok(view)
    }

    async fn find_practice_submission(
        &self,
        student: &UserId,
        submission_id: i64,
    ) -> DomainResult<Option<ProgrammingSubmissionView>> {
        let row = sqlx::query("SELECT submission_id,problem_id,course_id,language_key,status,score,total_score,created_at,compile_log FROM programming_submission WHERE submission_id=? AND student_id=? AND exam_id IS NULL LIMIT 1")
            .bind(submission_id).bind(student.as_str()).fetch_optional(&self.pool).await.map_err(Self::err)?;
        let Some(row) = row else { return Ok(None) };
        let mut view = map_submission(row)?;
        // 只回传序号、状态、耗时、内存与得分；输入与期望输出永不返回学生端。
        // Unified 单表中 status=NULL 的行是尚未判题的快照，不能作为结果展示。
        let cases_sql = match self.case_schema {
            SubmissionCaseSchema::Legacy =>
                "SELECT case_no,status,exec_time_ms,exec_memory_kb,score FROM programming_submission_case WHERE submission_id=? ORDER BY case_no",
            SubmissionCaseSchema::Unified =>
                "SELECT case_no,status,exec_time_ms,exec_memory_kb,score FROM programming_submission_case WHERE submission_id=? AND status IS NOT NULL ORDER BY case_no",
        };
        let cases = sqlx::query(cases_sql)
            .bind(submission_id)
            .fetch_all(&self.pool)
            .await
            .map_err(Self::err)?;
        view.cases = cases
            .into_iter()
            .map(|c| {
                Ok(ProgrammingCaseResult {
                    case_no: c.try_get("case_no").map_err(Self::err)?,
                    status: c.try_get("status").map_err(Self::err)?,
                    exec_time_ms: c.try_get("exec_time_ms").map_err(Self::err)?,
                    exec_memory_kb: c.try_get("exec_memory_kb").map_err(Self::err)?,
                    score: c.try_get("score").map_err(Self::err)?,
                })
            })
            .collect::<DomainResult<Vec<_>>>()?;
        Ok(Some(view))
    }

    async fn create(&self, creator: &UserId, p: &NewProgrammingProblem) -> DomainResult<i64> {
        let result = sqlx::query("INSERT INTO programming_problem (title, description, difficulty, time_limit_ms, memory_limit_mb, language_key, is_public, creator_id) VALUES (?, ?, ?, ?, ?, ?, 0, ?)")
            .bind(&p.title).bind(&p.description).bind(p.difficulty).bind(p.time_limit_ms)
            .bind(p.memory_limit_mb).bind(&p.language_key).bind(creator.as_str())
            .execute(&self.pool).await.map_err(Self::err)?;
        Ok(result.last_insert_id() as i64)
    }

    async fn list_for_creator(
        &self,
        creator: &UserId,
        limit: i64,
    ) -> DomainResult<Vec<ProgrammingProblemSummary>> {
        let rows = sqlx::query("SELECT problem_id,title,description,difficulty,time_limit_ms AS time_limit,memory_limit_mb AS memory_limit,language_key AS language,creator_id,created_at AS create_time FROM programming_problem WHERE creator_id=? AND archived_at IS NULL ORDER BY created_at DESC,problem_id DESC LIMIT ?")
            .bind(creator.as_str()).bind(limit.clamp(1, 200)).fetch_all(&self.pool).await.map_err(Self::err)?;
        rows.into_iter().map(map_row).collect()
    }

    async fn list_public(&self, limit: i64) -> DomainResult<Vec<ProgrammingProblemSummary>> {
        let rows = sqlx::query("SELECT problem_id,title,description,difficulty,time_limit_ms AS time_limit,memory_limit_mb AS memory_limit,language_key AS language,creator_id,created_at AS create_time FROM programming_problem WHERE is_public=1 AND archived_at IS NULL ORDER BY created_at DESC,problem_id DESC LIMIT ?")
            .bind(limit.clamp(1, 200)).fetch_all(&self.pool).await.map_err(Self::err)?;
        rows.into_iter().map(map_row).collect()
    }

    async fn replace_test_cases(
        &self,
        creator: &UserId,
        id: &ProblemId,
        cases: &[ProgrammingTestCase],
    ) -> DomainResult<bool> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        let owner = sqlx::query("SELECT problem_id FROM programming_problem WHERE problem_id=? AND creator_id=? AND archived_at IS NULL AND is_public=0 FOR UPDATE")
            .bind(id.get()).bind(creator.as_str()).fetch_optional(&mut *tx).await.map_err(Self::err)?;
        if owner.is_none() {
            return Ok(false);
        }
        sqlx::query("DELETE FROM programming_test_case WHERE problem_id=?")
            .bind(id.get())
            .execute(&mut *tx)
            .await
            .map_err(Self::err)?;
        for case in cases {
            sqlx::query("INSERT INTO programming_test_case(problem_id,input_data,expected_output,score,is_sample,is_private) VALUES(?,?,?,?,?,?)")
                .bind(id.get()).bind(case.input.as_bytes()).bind(case.expected_output.as_bytes())
                .bind(case.score).bind(case.is_sample).bind(!case.is_sample)
                .execute(&mut *tx).await.map_err(Self::err)?;
        }
        tx.commit().await.map_err(Self::err)?;
        Ok(true)
    }

    async fn list_test_cases_for_owner(
        &self,
        creator: &UserId,
        id: &ProblemId,
    ) -> DomainResult<Option<Vec<ProgrammingTestCase>>> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        let owner = sqlx::query("SELECT problem_id FROM programming_problem WHERE problem_id=? AND creator_id=? AND archived_at IS NULL FOR SHARE")
            .bind(id.get()).bind(creator.as_str()).fetch_optional(&mut *tx).await.map_err(Self::err)?;
        if owner.is_none() {
            return Ok(None);
        }
        let rows = sqlx::query("SELECT input_data,expected_output,score,is_sample FROM programming_test_case WHERE problem_id=? ORDER BY case_id")
            .bind(id.get()).fetch_all(&mut *tx).await.map_err(Self::err)?;
        let cases = rows
            .into_iter()
            .map(map_case)
            .collect::<DomainResult<Vec<_>>>()?;
        tx.commit().await.map_err(Self::err)?;
        Ok(Some(cases))
    }

    async fn list_course_assignments_for_owner(
        &self,
        creator: &UserId,
        id: &ProblemId,
    ) -> DomainResult<Option<Vec<String>>> {
        let owner: Option<i64> = sqlx::query_scalar(
            "SELECT problem_id FROM programming_problem WHERE problem_id=? AND creator_id=? AND archived_at IS NULL",
        )
        .bind(id.get())
        .bind(creator.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::err)?;
        if owner.is_none() {
            return Ok(None);
        }
        // 只回本人任教的课程，避免暴露他人的课程编号。
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT a.course_id FROM programming_course_assignment a JOIN course c ON c.course_id=a.course_id WHERE a.problem_id=? AND c.teacher_id=? ORDER BY a.course_id",
        )
        .bind(id.get())
        .bind(creator.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(Self::err)?;
        Ok(Some(rows))
    }

    async fn list_assigned_for_student(
        &self,
        student: &UserId,
    ) -> DomainResult<Vec<ProgrammingProblemSummary>> {
        let rows = sqlx::query("SELECT p.problem_id,p.title,p.description,p.difficulty,p.time_limit_ms AS time_limit,p.memory_limit_mb AS memory_limit,p.language_key AS language,p.creator_id,p.created_at AS create_time,MIN(a.course_id) AS course_id FROM programming_problem p JOIN programming_course_assignment a ON a.problem_id=p.problem_id JOIN course c ON c.course_id=a.course_id JOIN course_class cc ON cc.course_id=c.course_id JOIN class_member cm ON cm.class_id=cc.class_id AND cm.status='active' JOIN student s ON s.id=cm.student_id AND s.id=(SELECT roster_student_id FROM platform_student_roster_identity WHERE platform_user_id=? LIMIT 1) JOIN school_class sc ON sc.id=cc.class_id AND sc.status='active' AND sc.expires_at>CURRENT_TIMESTAMP WHERE c.visible=1 AND c.subject='信息技术' AND p.archived_at IS NULL AND p.is_public=0 AND p.creator_id=c.teacher_id GROUP BY p.problem_id ORDER BY p.created_at DESC,p.problem_id DESC LIMIT 200")
            .bind(student.as_str()).fetch_all(&self.pool).await.map_err(Self::err)?;
        rows.into_iter()
            .map(|row| {
                let course_id: Option<String> = row.try_get("course_id").map_err(Self::err)?;
                let mut summary = map_row(row)?;
                summary.course_id = course_id;
                Ok(summary)
            })
            .collect()
    }

    async fn list_samples_for_student(
        &self,
        student: &UserId,
        id: &ProblemId,
    ) -> DomainResult<Option<Vec<ProgrammingSample>>> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        let visible = sqlx::query("SELECT p.problem_id FROM programming_problem p JOIN programming_course_assignment a ON a.problem_id=p.problem_id JOIN course c ON c.course_id=a.course_id JOIN course_class cc ON cc.course_id=c.course_id JOIN class_member cm ON cm.class_id=cc.class_id AND cm.status='active' JOIN student s ON s.id=cm.student_id AND s.id=(SELECT roster_student_id FROM platform_student_roster_identity WHERE platform_user_id=? LIMIT 1) JOIN school_class sc ON sc.id=cc.class_id AND sc.status='active' AND sc.expires_at>CURRENT_TIMESTAMP WHERE c.visible=1 AND c.subject='信息技术' AND p.problem_id=? AND p.archived_at IS NULL AND p.is_public=0 AND p.creator_id=c.teacher_id LIMIT 1 FOR SHARE")
            .bind(student.as_str()).bind(id.get()).fetch_optional(&mut *tx).await.map_err(Self::err)?;
        if visible.is_none() {
            return Ok(None);
        }
        let rows = sqlx::query("SELECT input_data,expected_output FROM programming_test_case WHERE problem_id=? AND is_sample=1 AND is_private=0 ORDER BY case_id")
            .bind(id.get()).fetch_all(&mut *tx).await.map_err(Self::err)?;
        let cases = rows
            .into_iter()
            .map(|row| {
                Ok(ProgrammingSample {
                    input: String::from_utf8(
                        row.try_get::<Vec<u8>, _>("input_data").map_err(Self::err)?,
                    )
                    .map_err(|_| DomainError::internal("样例输入不是有效 UTF-8"))?,
                    expected_output: String::from_utf8(
                        row.try_get::<Vec<u8>, _>("expected_output")
                            .map_err(Self::err)?,
                    )
                    .map_err(|_| DomainError::internal("样例输出不是有效 UTF-8"))?,
                })
            })
            .collect::<DomainResult<Vec<_>>>()?;
        tx.commit().await.map_err(Self::err)?;
        Ok(Some(cases))
    }

    async fn unassign_from_course(
        &self,
        teacher: &UserId,
        course_id: &str,
        id: &ProblemId,
    ) -> DomainResult<bool> {
        let result = sqlx::query("DELETE a FROM programming_course_assignment a JOIN programming_problem p ON p.problem_id=a.problem_id JOIN course c ON c.course_id=a.course_id WHERE a.problem_id=? AND a.course_id=? AND a.assigned_by=? AND p.creator_id=? AND c.teacher_id=?")
            .bind(id.get()).bind(course_id).bind(teacher.as_str()).bind(teacher.as_str()).bind(teacher.as_str())
            .execute(&self.pool).await.map_err(Self::err)?;
        Ok(result.rows_affected() == 1)
    }

    async fn assign_to_course(
        &self,
        teacher: &UserId,
        course_id: &str,
        id: &ProblemId,
    ) -> DomainResult<bool> {
        let result = sqlx::query("INSERT INTO programming_course_assignment(problem_id,course_id,assigned_by) SELECT p.problem_id,c.course_id,? FROM programming_problem p JOIN course c ON c.course_id=? AND c.teacher_id=? AND c.subject='信息技术' WHERE p.problem_id=? AND p.creator_id=? AND p.archived_at IS NULL AND p.is_public=0 ON DUPLICATE KEY UPDATE assigned_by=VALUES(assigned_by)")
            .bind(teacher.as_str()).bind(course_id).bind(teacher.as_str()).bind(id.get()).bind(teacher.as_str())
            .execute(&self.pool).await.map_err(Self::err)?;
        Ok(result.rows_affected() > 0)
    }

    async fn map_roster_identity(
        &self,
        actor: &UserId,
        student: &UserId,
        roster_student_id: i64,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        let role: Option<String> =
            sqlx::query_scalar("SELECT role FROM `user` WHERE user_id=? FOR UPDATE")
                .bind(actor.as_str())
                .fetch_optional(&mut *tx)
                .await
                .map_err(Self::err)?;
        if role.as_deref() != Some("ADMIN") {
            return Err(DomainError::Forbidden);
        }
        let student_role: Option<String> =
            sqlx::query_scalar("SELECT role FROM `user` WHERE user_id=? FOR UPDATE")
                .bind(student.as_str())
                .fetch_optional(&mut *tx)
                .await
                .map_err(Self::err)?;
        if student_role.as_deref() != Some("STUDENT") {
            return Err(DomainError::invalid("目标账号不是学生账号"));
        }
        sqlx::query("INSERT INTO platform_student_roster_identity(roster_student_id,platform_user_id,mapped_by) VALUES(?,?,?)")
            .bind(roster_student_id).bind(student.as_str()).bind(actor.as_str()).execute(&mut *tx).await.map_err(Self::err)?;
        sqlx::query("INSERT INTO platform_student_roster_identity_audit(roster_student_id,platform_user_id,action_key,actor_id) VALUES(?,?,'MAP',?)")
            .bind(roster_student_id).bind(student.as_str()).bind(actor.as_str()).execute(&mut *tx).await.map_err(Self::err)?;
        tx.commit().await.map_err(Self::err)?;
        Ok(())
    }

    async fn unmap_roster_identity(&self, actor: &UserId, student: &UserId) -> DomainResult<bool> {
        let mut tx = self.pool.begin().await.map_err(Self::err)?;
        let role: Option<String> =
            sqlx::query_scalar("SELECT role FROM `user` WHERE user_id=? FOR UPDATE")
                .bind(actor.as_str())
                .fetch_optional(&mut *tx)
                .await
                .map_err(Self::err)?;
        if role.as_deref() != Some("ADMIN") {
            return Err(DomainError::Forbidden);
        }
        let roster: Option<i64> = sqlx::query_scalar("SELECT roster_student_id FROM platform_student_roster_identity WHERE platform_user_id=? FOR UPDATE")
            .bind(student.as_str()).fetch_optional(&mut *tx).await.map_err(Self::err)?;
        let Some(roster) = roster else {
            return Ok(false);
        };
        sqlx::query("DELETE FROM platform_student_roster_identity WHERE platform_user_id=?")
            .bind(student.as_str())
            .execute(&mut *tx)
            .await
            .map_err(Self::err)?;
        sqlx::query("INSERT INTO platform_student_roster_identity_audit(roster_student_id,platform_user_id,action_key,actor_id) VALUES(?,?,'UNMAP',?)")
            .bind(roster).bind(student.as_str()).bind(actor.as_str()).execute(&mut *tx).await.map_err(Self::err)?;
        tx.commit().await.map_err(Self::err)?;
        Ok(true)
    }

    async fn roster_identity_exists(&self, student: &UserId) -> DomainResult<bool> {
        let exists: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM platform_student_roster_identity i JOIN `user` u ON u.user_id=i.platform_user_id AND u.role='STUDENT' WHERE i.platform_user_id=?)")
            .bind(student.as_str()).fetch_one(&self.pool).await.map_err(Self::err)?;
        Ok(exists == 1)
    }

    async fn find_owned(
        &self,
        creator: &UserId,
        id: &ProblemId,
    ) -> DomainResult<Option<ProgrammingProblemSummary>> {
        let row = sqlx::query("SELECT problem_id,title,description,difficulty,time_limit_ms AS time_limit,memory_limit_mb AS memory_limit,language_key AS language,creator_id,created_at AS create_time FROM programming_problem WHERE problem_id=? AND creator_id=? AND archived_at IS NULL LIMIT 1")
            .bind(id.get()).bind(creator.as_str()).fetch_optional(&self.pool).await.map_err(Self::err)?;
        row.map(map_row).transpose()
    }

    async fn update_owned(
        &self,
        creator: &UserId,
        id: &ProblemId,
        p: &NewProgrammingProblem,
    ) -> DomainResult<bool> {
        let result = sqlx::query("UPDATE programming_problem SET title=?,description=?,difficulty=?,time_limit_ms=?,memory_limit_mb=?,language_key=?,updated_at=CURRENT_TIMESTAMP WHERE problem_id=? AND creator_id=? AND archived_at IS NULL AND is_public=0")
            .bind(&p.title).bind(&p.description).bind(p.difficulty).bind(p.time_limit_ms)
            .bind(p.memory_limit_mb).bind(&p.language_key).bind(id.get()).bind(creator.as_str())
            .execute(&self.pool).await.map_err(Self::err)?;
        Ok(result.rows_affected() == 1)
    }

    async fn archive_owned(&self, creator: &UserId, id: &ProblemId) -> DomainResult<bool> {
        let result = sqlx::query("UPDATE programming_problem SET archived_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE problem_id=? AND creator_id=? AND archived_at IS NULL AND is_public=0")
            .bind(id.get()).bind(creator.as_str()).execute(&self.pool).await.map_err(Self::err)?;
        Ok(result.rows_affected() == 1)
    }
}
