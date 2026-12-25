use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::course::CourseId;
use domain::error::{DomainError, DomainResult};
use domain::lesson::{Lesson, LiveSession, Material, MaterialKind, SessionStatus};
use domain::repository::{LessonRepository, MaterialRepository, SessionRepository};
use domain::user::UserId;
use sqlx::{FromRow, MySqlPool};

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

fn ts(v: NaiveDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(v, Utc)
}

// ===================== 课时 =====================

pub struct MySqlLessonRepository {
    pool: MySqlPool,
}

impl MySqlLessonRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

#[derive(FromRow)]
struct LessonRow {
    lesson_id: String,
    course_id: String,
    title: String,
    summary: String,
    sort_no: i32,
    visible: i8,
    created_at: NaiveDateTime,
}

impl LessonRow {
    fn into_domain(self) -> DomainResult<Lesson> {
        Ok(Lesson {
            id: self.lesson_id,
            course_id: CourseId::new(&self.course_id)?,
            title: self.title,
            summary: self.summary,
            sort_no: self.sort_no,
            visible: self.visible != 0,
            created_at: ts(self.created_at),
        })
    }
}

const LESSON_SELECT: &str =
    "SELECT lesson_id, course_id, title, summary, sort_no, visible, created_at FROM course_lesson";

#[async_trait]
impl LessonRepository for MySqlLessonRepository {
    async fn list_by_course(
        &self,
        course: &CourseId,
        only_visible: bool,
    ) -> DomainResult<Vec<Lesson>> {
        let sql = if only_visible {
            format!("{LESSON_SELECT} WHERE course_id = ? AND visible = 1 ORDER BY sort_no ASC, created_at ASC")
        } else {
            format!("{LESSON_SELECT} WHERE course_id = ? ORDER BY sort_no ASC, created_at ASC")
        };
        let rows: Vec<LessonRow> = sqlx::query_as(&sql)
            .bind(course.as_str())
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(LessonRow::into_domain).collect()
    }

    async fn find(&self, id: &str) -> DomainResult<Option<Lesson>> {
        let sql = format!("{LESSON_SELECT} WHERE lesson_id = ? LIMIT 1");
        let row: Option<LessonRow> = sqlx::query_as(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(LessonRow::into_domain).transpose()
    }

    async fn insert(&self, l: &Lesson) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO course_lesson (lesson_id, course_id, title, summary, sort_no, visible, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&l.id)
        .bind(l.course_id.as_str())
        .bind(&l.title)
        .bind(&l.summary)
        .bind(l.sort_no)
        .bind(if l.visible { 1i8 } else { 0i8 })
        .bind(l.created_at.naive_utc())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn update(&self, l: &Lesson) -> DomainResult<()> {
        sqlx::query("UPDATE course_lesson SET title = ?, summary = ?, sort_no = ?, visible = ? WHERE lesson_id = ?")
            .bind(&l.title)
            .bind(&l.summary)
            .bind(l.sort_no)
            .bind(if l.visible { 1i8 } else { 0i8 })
            .bind(&l.id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn delete(&self, id: &str) -> DomainResult<()> {
        sqlx::query("DELETE FROM course_lesson WHERE lesson_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn next_sort(&self, course: &CourseId) -> DomainResult<i32> {
        let v: Option<(i32,)> = sqlx::query_as(
            "SELECT COALESCE(MAX(sort_no), -1) FROM course_lesson WHERE course_id = ?",
        )
        .bind(course.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(v.map(|r| r.0 + 1).unwrap_or(0))
    }
}

// ===================== 课件条目 =====================

pub struct MySqlMaterialRepository {
    pool: MySqlPool,
}

impl MySqlMaterialRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

#[derive(FromRow)]
struct MaterialRow {
    material_id: String,
    course_id: String,
    lesson_id: Option<String>,
    title: String,
    kind: String,
    content: Option<String>,
    student_content: Option<String>,
    editor_json: Option<String>,
    file_id: Option<String>,
    sort_no: i32,
    visible: i8,
    created_at: NaiveDateTime,
}

impl MaterialRow {
    fn into_domain(self) -> DomainResult<Material> {
        Ok(Material {
            id: self.material_id,
            course_id: CourseId::new(&self.course_id)?,
            lesson_id: self.lesson_id,
            title: self.title,
            kind: MaterialKind::parse(&self.kind),
            content: self.content.unwrap_or_default(),
            student_content: self.student_content,
            editor_json: self.editor_json,
            file_id: self.file_id,
            sort_no: self.sort_no,
            visible: self.visible != 0,
            created_at: ts(self.created_at),
        })
    }
}

const MAT_SELECT: &str = "SELECT material_id, course_id, lesson_id, title, kind, content, \
                               student_content, editor_json, file_id, \
                               sort_no, visible, created_at FROM course_material";

#[async_trait]
impl MaterialRepository for MySqlMaterialRepository {
    async fn list_by_course(
        &self,
        course: &CourseId,
        only_visible: bool,
    ) -> DomainResult<Vec<Material>> {
        let sql = if only_visible {
            format!("{MAT_SELECT} WHERE course_id = ? AND visible = 1 ORDER BY sort_no ASC, created_at ASC")
        } else {
            format!("{MAT_SELECT} WHERE course_id = ? ORDER BY sort_no ASC, created_at ASC")
        };
        let rows: Vec<MaterialRow> = sqlx::query_as(&sql)
            .bind(course.as_str())
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(MaterialRow::into_domain).collect()
    }

    async fn list_by_lesson(&self, lesson_id: &str) -> DomainResult<Vec<Material>> {
        let sql = format!("{MAT_SELECT} WHERE lesson_id = ? ORDER BY sort_no ASC, created_at ASC");
        let rows: Vec<MaterialRow> = sqlx::query_as(&sql)
            .bind(lesson_id)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(MaterialRow::into_domain).collect()
    }

    async fn find(&self, id: &str) -> DomainResult<Option<Material>> {
        let sql = format!("{MAT_SELECT} WHERE material_id = ? LIMIT 1");
        let row: Option<MaterialRow> = sqlx::query_as(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(MaterialRow::into_domain).transpose()
    }

    async fn insert(&self, m: &Material) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO course_material (material_id, course_id, lesson_id, title, kind,
                                          content, student_content, editor_json,
                                          file_id, sort_no, visible, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&m.id)
        .bind(m.course_id.as_str())
        .bind(m.lesson_id.as_deref())
        .bind(&m.title)
        .bind(m.kind.as_str())
        .bind(&m.content)
        .bind(m.student_content.as_deref())
        .bind(m.editor_json.as_deref())
        .bind(m.file_id.as_deref())
        .bind(m.sort_no)
        .bind(if m.visible { 1i8 } else { 0i8 })
        .bind(m.created_at.naive_utc())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn update(&self, m: &Material) -> DomainResult<()> {
        sqlx::query(
            "UPDATE course_material SET title = ?, content = ?, student_content = ?, editor_json = ?,
                                        lesson_id = ?, sort_no = ?, visible = ?
             WHERE material_id = ?",
        )
        .bind(&m.title)
        .bind(&m.content)
        .bind(m.student_content.as_deref())
        .bind(m.editor_json.as_deref())
        .bind(m.lesson_id.as_deref())
        .bind(m.sort_no)
        .bind(if m.visible { 1i8 } else { 0i8 })
        .bind(&m.id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn delete(&self, id: &str) -> DomainResult<()> {
        sqlx::query("DELETE FROM course_material WHERE material_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn next_sort(&self, course: &CourseId, lesson_id: Option<&str>) -> DomainResult<i32> {
        let v: Option<(i32,)> = match lesson_id {
            Some(lid) => sqlx::query_as("SELECT COALESCE(MAX(sort_no), -1) FROM course_material WHERE lesson_id = ?")
                .bind(lid)
                .fetch_optional(&self.pool)
                .await
                .map_err(map_err)?,
            None => sqlx::query_as(
                "SELECT COALESCE(MAX(sort_no), -1) FROM course_material WHERE course_id = ? AND lesson_id IS NULL",
            )
            .bind(course.as_str())
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?,
        };
        Ok(v.map(|r| r.0 + 1).unwrap_or(0))
    }

    async fn clear_lesson(&self, lesson_id: &str) -> DomainResult<()> {
        sqlx::query("UPDATE course_material SET lesson_id = NULL WHERE lesson_id = ?")
            .bind(lesson_id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }
}

// ===================== 上课会话 =====================

pub struct MySqlSessionRepository {
    pool: MySqlPool,
}

impl MySqlSessionRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

#[derive(FromRow)]
struct SessionRow {
    session_id: String,
    course_id: String,
    class_id: Option<String>,
    lesson_id: Option<String>,
    material_id: Option<String>,
    teacher_id: String,
    status: String,
    follow_enabled: i8,
    stage_fullscreen: i8,
    started_at: NaiveDateTime,
    ended_at: Option<NaiveDateTime>,
}

impl SessionRow {
    fn into_domain(self) -> DomainResult<LiveSession> {
        Ok(LiveSession {
            id: self.session_id,
            course_id: CourseId::new(&self.course_id)?,
            class_id: self.class_id,
            lesson_id: self.lesson_id,
            material_id: self.material_id,
            teacher_id: UserId::new(&self.teacher_id)?,
            status: SessionStatus::parse(&self.status),
            follow_enabled: self.follow_enabled != 0,
            stage_fullscreen: self.stage_fullscreen != 0,
            started_at: ts(self.started_at),
            ended_at: self.ended_at.map(ts),
        })
    }
}

const SESS_SELECT: &str =
    "SELECT session_id, course_id, class_id, lesson_id, material_id, teacher_id, \
                               status, follow_enabled, stage_fullscreen, started_at, ended_at FROM class_session";

/// LIVE 会话的总时长上限（小时）。
///
/// 教师直接关浏览器 / 断网 / 断电时，客户端没有机会发「下课」，记录会永久停在 LIVE，
/// 学生端就会一直显示“正在上课”。心跳能覆盖绝大多数情况，这里再加一道总时长兜底：
/// 就算某个页面一直开着不动，也不能让一条会话挂一整天。
/// 默认 6 小时（正常一次课远小于这个数），可用 LIVE_SESSION_MAX_HOURS 覆盖。
pub fn live_max_age_hours() -> i64 {
    static HOURS: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *HOURS.get_or_init(|| {
        std::env::var("LIVE_SESSION_MAX_HOURS")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(6)
    })
}

/// 心跳空闲上限（分钟）：教师端多久没来轮询就算掉线。
///
/// 取 45 分钟而不是几十秒，是为了容错：老师切到另一门课备课、或者中途断网一分钟，
/// 都不应该把正在上的课判死。真关了浏览器，学生最多多看 45 分钟“正在上课”，
/// 比原来一直挂着强得多。可用 LIVE_SESSION_IDLE_MINUTES 覆盖。
pub fn live_idle_minutes() -> i64 {
    static MINUTES: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *MINUTES.get_or_init(|| {
        std::env::var("LIVE_SESSION_IDLE_MINUTES")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(45)
    })
}

/// 心跳的最小写库间隔：教师端 12 秒轮询一次，没必要每次都写一行。
const HEARTBEAT_MIN_INTERVAL_SECS: i64 = 20;

/// 截止点用 Rust 侧算好再绑定，不用 MySQL 的 NOW()：库里存的是 UTC 朴素时间，
/// 而 NOW() 跟着会话时区走，服务器时区一改比较就会错位。
fn live_cutoff() -> NaiveDateTime {
    let hours = chrono::TimeDelta::try_hours(live_max_age_hours()).unwrap_or_default();
    chrono::Utc::now().naive_utc() - hours
}

/// 心跳空洞的起点。
fn idle_cutoff() -> NaiveDateTime {
    let minutes = chrono::TimeDelta::try_minutes(live_idle_minutes()).unwrap_or_default();
    chrono::Utc::now().naive_utc() - minutes
}

/// “这条会话还活着”的 SQL 片段，两个占位符依次是：总时长截止点、空闲截止点。
/// 用 COALESCE 兜底：老数据或刚插入的行 last_seen_at 可能为空，按 started_at 算。
const ALIVE_SQL: &str =
    "status = 'LIVE' AND started_at > ? AND COALESCE(last_seen_at, started_at) > ?";

/// 反过来：“已经可以判死”的 SQL 片段，参数顺序与 ALIVE_SQL 一致。
const DEAD_SQL: &str =
    "status = 'LIVE' AND (started_at <= ? OR COALESCE(last_seen_at, started_at) <= ?)";

#[async_trait]
impl SessionRepository for MySqlSessionRepository {
    async fn active_by_course(&self, course: &CourseId) -> DomainResult<Option<LiveSession>> {
        let sql = format!(
            "{SESS_SELECT} WHERE course_id = ? AND {ALIVE_SQL} ORDER BY started_at DESC LIMIT 1"
        );
        let row: Option<SessionRow> = sqlx::query_as(&sql)
            .bind(course.as_str())
            .bind(live_cutoff())
            .bind(idle_cutoff())
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(SessionRow::into_domain).transpose()
    }

    async fn find(&self, id: &str) -> DomainResult<Option<LiveSession>> {
        let sql = format!("{SESS_SELECT} WHERE session_id = ? LIMIT 1");
        let row: Option<SessionRow> = sqlx::query_as(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(SessionRow::into_domain).transpose()
    }

    async fn insert(&self, s: &LiveSession) -> DomainResult<()> {
        // 开课即视为一次心跳，否则要等教师端下一轮轮询（≤12 秒）才会有 last_seen_at
        sqlx::query(
            "INSERT INTO class_session (session_id, course_id, class_id, lesson_id, material_id, teacher_id,
                                        status, follow_enabled, stage_fullscreen, started_at, last_seen_at, ended_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&s.id)
        .bind(s.course_id.as_str())
        .bind(s.class_id.as_deref())
        .bind(s.lesson_id.as_deref())
        .bind(s.material_id.as_deref())
        .bind(s.teacher_id.as_str())
        .bind(s.status.as_str())
        .bind(if s.follow_enabled { 1i8 } else { 0i8 })
        .bind(if s.stage_fullscreen { 1i8 } else { 0i8 })
        .bind(s.started_at.naive_utc())
        .bind(s.started_at.naive_utc())
        .bind(s.ended_at.map(|t| t.naive_utc()))
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn touch(&self, id: &str) -> DomainResult<()> {
        // 只在心跳已经过期（或从未写过）时才落库：教师端 12 秒轮询一次，
        // 每次都写等于给 MySQL 白送一倍写流量。
        let now = chrono::Utc::now().naive_utc();
        let stale_before =
            now - chrono::TimeDelta::try_seconds(HEARTBEAT_MIN_INTERVAL_SECS).unwrap_or_default();
        sqlx::query(
            "UPDATE class_session SET last_seen_at = ?
              WHERE session_id = ? AND status = 'LIVE'
                AND (last_seen_at IS NULL OR last_seen_at < ?)",
        )
        .bind(now)
        .bind(id)
        .bind(stale_before)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn update(&self, s: &LiveSession) -> DomainResult<()> {
        sqlx::query(
            "UPDATE class_session SET lesson_id = ?, material_id = ?, status = ?, follow_enabled = ?, stage_fullscreen = ?, ended_at = ?
             WHERE session_id = ?",
        )
        .bind(s.lesson_id.as_deref())
        .bind(s.material_id.as_deref())
        .bind(s.status.as_str())
        .bind(if s.follow_enabled { 1i8 } else { 0i8 })
        .bind(if s.stage_fullscreen { 1i8 } else { 0i8 })
        .bind(s.ended_at.map(|t| t.naive_utc()))
        .bind(&s.id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn end_all(&self, course: &CourseId, teacher: &UserId) -> DomainResult<()> {
        sqlx::query(
            "UPDATE class_session SET status = 'ENDED', ended_at = ?
             WHERE course_id = ? AND teacher_id = ? AND status = 'LIVE'",
        )
        .bind(chrono::Utc::now().naive_utc())
        .bind(course.as_str())
        .bind(teacher.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn list_recent(&self, course: &CourseId, limit: i64) -> DomainResult<Vec<LiveSession>> {
        let sql = format!("{SESS_SELECT} WHERE course_id = ? ORDER BY started_at DESC LIMIT ?");
        let rows: Vec<SessionRow> = sqlx::query_as(&sql)
            .bind(course.as_str())
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(SessionRow::into_domain).collect()
    }

    async fn expire_stale(&self) -> DomainResult<Vec<String>> {
        let (hard, idle) = (live_cutoff(), idle_cutoff());
        let courses: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT DISTINCT course_id FROM class_session WHERE {DEAD_SQL}"
        ))
        .bind(hard)
        .bind(idle)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        if courses.is_empty() {
            return Ok(courses);
        }
        sqlx::query(&format!(
            "UPDATE class_session SET status = 'ENDED', ended_at = ? WHERE {DEAD_SQL}"
        ))
        .bind(chrono::Utc::now().naive_utc())
        .bind(hard)
        .bind(idle)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(courses)
    }
}
