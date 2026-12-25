//! 教师课表 MySQL 仓储。

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::error::{DomainError, DomainResult};
use domain::repository::ScheduleRepository;
use domain::schedule::{ScheduleEntry, TeacherSchedule};
use sqlx::{MySqlPool, Row};

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

fn to_utc(raw: NaiveDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(raw, Utc)
}

pub struct MySqlScheduleRepository {
    pool: MySqlPool,
}

impl MySqlScheduleRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

const COLS: &str = "teacher_id, title, source_kind, original_name, stored_path, size,
                    entries_json, remind_minutes, updated_at";

fn from_row(r: sqlx::mysql::MySqlRow) -> DomainResult<TeacherSchedule> {
    let entries_json: String = r.try_get("entries_json").map_err(map_err)?;
    let entries: Vec<ScheduleEntry> = if entries_json.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&entries_json)
            .map_err(|e| DomainError::internal(format!("课表数据损坏：{e}")))?
    };
    Ok(TeacherSchedule {
        teacher_id: r.try_get("teacher_id").map_err(map_err)?,
        title: r.try_get("title").map_err(map_err)?,
        source_kind: r.try_get("source_kind").map_err(map_err)?,
        original_name: r.try_get("original_name").map_err(map_err)?,
        stored_path: r.try_get("stored_path").map_err(map_err)?,
        size: r.try_get("size").map_err(map_err)?,
        entries,
        remind_minutes: r.try_get("remind_minutes").map_err(map_err)?,
        updated_at: to_utc(r.try_get("updated_at").map_err(map_err)?),
    })
}

#[async_trait]
impl ScheduleRepository for MySqlScheduleRepository {
    async fn find_by_teacher(&self, teacher_id: &str) -> DomainResult<Option<TeacherSchedule>> {
        let sql = format!("SELECT {COLS} FROM teacher_schedule WHERE teacher_id = ?");
        let row = sqlx::query(&sql)
            .bind(teacher_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(from_row).transpose()
    }

    async fn save(&self, schedule: &TeacherSchedule) -> DomainResult<()> {
        let entries = serde_json::to_string(&schedule.entries)
            .map_err(|e| DomainError::internal(format!("课表数据序列化失败：{e}")))?;
        sqlx::query(
            "INSERT INTO teacher_schedule
               (teacher_id, title, source_kind, original_name, stored_path, size,
                entries_json, remind_minutes, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON DUPLICATE KEY UPDATE
                title = VALUES(title), source_kind = VALUES(source_kind),
                original_name = VALUES(original_name), stored_path = VALUES(stored_path),
                size = VALUES(size), entries_json = VALUES(entries_json),
                remind_minutes = VALUES(remind_minutes), updated_at = VALUES(updated_at)",
        )
        .bind(&schedule.teacher_id)
        .bind(&schedule.title)
        .bind(&schedule.source_kind)
        .bind(&schedule.original_name)
        .bind(&schedule.stored_path)
        .bind(schedule.size)
        .bind(entries)
        .bind(schedule.remind_minutes)
        .bind(schedule.updated_at.naive_utc())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn delete(&self, teacher_id: &str) -> DomainResult<()> {
        sqlx::query("DELETE FROM teacher_schedule WHERE teacher_id = ?")
            .bind(teacher_id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }
}
