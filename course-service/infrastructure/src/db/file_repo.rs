use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use domain::course::CourseId;
use domain::error::{DomainError, DomainResult};
use domain::file::{CourseFile, FileKind, RelativePath};
use domain::repository::CourseFileRepository;
use sqlx::{FromRow, MySqlPool};

pub struct MySqlCourseFileRepository {
    pool: MySqlPool,
}

impl MySqlCourseFileRepository {
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
}

#[derive(FromRow)]
struct FileRow {
    file_id: String,
    course_id: String,
    original_name: String,
    stored_path: String,
    size: i64,
    kind: String,
    category: String,
    sha256: Option<String>,
    compressed: i8,
    stored_size: Option<i64>,
    visible: i8,
    created_at: NaiveDateTime,
}

impl FileRow {
    fn into_domain(self) -> DomainResult<CourseFile> {
        Ok(CourseFile {
            id: self.file_id,
            course_id: CourseId::new(&self.course_id)?,
            original_name: self.original_name,
            stored_path: RelativePath::new(&self.stored_path)?,
            size: self.size,
            kind: FileKind::parse(&self.kind),
            category: self.category,
            sha256: self.sha256,
            compressed: self.compressed != 0,
            stored_size: self.stored_size,
            visible: self.visible != 0,
            created_at: DateTime::<Utc>::from_naive_utc_and_offset(self.created_at, Utc),
        })
    }
}

fn map_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e.to_string())
}

const SELECT: &str =
    "SELECT file_id, course_id, original_name, stored_path, size, kind, category, \
                             sha256, compressed, stored_size, visible, created_at FROM course_file";

#[async_trait]
impl CourseFileRepository for MySqlCourseFileRepository {
    async fn list_by_course(
        &self,
        course: &CourseId,
        only_visible: bool,
    ) -> DomainResult<Vec<CourseFile>> {
        let sql = if only_visible {
            // 学生视角只列普通资料；教案与章节课件内部资源都不进资料列表。
            // 内部资源仍须通过 material 的 file_id 访问，由上传用例校验可见性。
            format!("{SELECT} WHERE course_id = ? AND visible = 1 AND category = 'material' ORDER BY created_at ASC")
        } else {
            format!("{SELECT} WHERE course_id = ? ORDER BY created_at ASC")
        };
        let rows: Vec<FileRow> = sqlx::query_as(&sql)
            .bind(course.as_str())
            .fetch_all(&self.pool)
            .await
            .map_err(map_err)?;
        rows.into_iter().map(FileRow::into_domain).collect()
    }

    async fn find(&self, id: &str) -> DomainResult<Option<CourseFile>> {
        let sql = format!("{SELECT} WHERE file_id = ? LIMIT 1");
        let row: Option<FileRow> = sqlx::query_as(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(FileRow::into_domain).transpose()
    }

    async fn find_by_ids(&self, ids: &[String]) -> DomainResult<Vec<CourseFile>> {
        let mut out = Vec::new();
        for chunk in ids.chunks(500) {
            if chunk.is_empty() {
                continue;
            }
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!("{SELECT} WHERE file_id IN ({placeholders})");
            let mut q = sqlx::query_as::<_, FileRow>(&sql);
            for id in chunk {
                q = q.bind(id);
            }
            let rows: Vec<FileRow> = q.fetch_all(&self.pool).await.map_err(map_err)?;
            out.extend(
                rows.into_iter()
                    .map(FileRow::into_domain)
                    .collect::<DomainResult<Vec<_>>>()?,
            );
        }
        Ok(out)
    }

    async fn insert(&self, f: &CourseFile) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO course_file (file_id, course_id, original_name, stored_path,
                                      size, kind, category, sha256, compressed, stored_size, visible, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&f.id)
        .bind(f.course_id.as_str())
        .bind(&f.original_name)
        .bind(f.stored_path.as_str())
        .bind(f.size)
        .bind(f.kind.as_str())
        .bind(&f.category)
        .bind(f.sha256.as_deref())
        .bind(if f.compressed { 1i8 } else { 0i8 })
        .bind(f.stored_size)
        .bind(if f.visible { 1i8 } else { 0i8 })
        .bind(f.created_at.naive_utc())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn update_content(&self, f: &CourseFile) -> DomainResult<()> {
        sqlx::query(
            "UPDATE course_file
             SET stored_path = ?, size = ?, sha256 = ?, compressed = ?, stored_size = ?
             WHERE file_id = ?",
        )
        .bind(f.stored_path.as_str())
        .bind(f.size)
        .bind(f.sha256.as_deref())
        .bind(if f.compressed { 1i8 } else { 0i8 })
        .bind(f.stored_size)
        .bind(&f.id)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn set_visible(&self, id: &str, visible: bool) -> DomainResult<()> {
        sqlx::query("UPDATE course_file SET visible = ? WHERE file_id = ?")
            .bind(if visible { 1i8 } else { 0i8 })
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn delete(&self, id: &str) -> DomainResult<()> {
        sqlx::query("DELETE FROM course_file WHERE file_id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn find_by_sha(
        &self,
        course: &CourseId,
        sha256: &str,
    ) -> DomainResult<Option<CourseFile>> {
        let sql = format!("{SELECT} WHERE course_id = ? AND sha256 = ? LIMIT 1");
        let row: Option<FileRow> = sqlx::query_as(&sql)
            .bind(course.as_str())
            .bind(sha256)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_err)?;
        row.map(FileRow::into_domain).transpose()
    }

    async fn count_by_path(&self, path: &str) -> DomainResult<i64> {
        let cnt: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM course_file WHERE stored_path = ?")
            .bind(path)
            .fetch_one(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(cnt.0)
    }

    async fn total_size_by_teacher(&self, teacher_id: &str) -> DomainResult<i64> {
        let total: i64 = sqlx::query_scalar(
            "SELECT CAST(COALESCE(SUM(f.size), 0) AS SIGNED)
               FROM course_file f
               JOIN course c ON c.course_id = f.course_id
              WHERE c.teacher_id = ?",
        )
        .bind(teacher_id)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(total)
    }
}
