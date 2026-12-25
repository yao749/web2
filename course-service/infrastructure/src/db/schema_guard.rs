//! 启动 schema 守卫：只读校验迁移账本与随代码打包的 lockfile，不执行 DDL。
//! 没有账本的历史库必须先由人工盘点并采用基线，不能静默跳过。

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationEntry {
    pub version: i64,
    pub filename: String,
    pub checksum: String,
}

#[derive(Debug)]
pub struct Manifest {
    pub schema_version: i64,
    pub migrations: Vec<MigrationEntry>,
}

impl Manifest {
    pub fn load() -> Result<Self, String> {
        Self::parse(include_str!("../../../migrations/migration-lock.json"))
    }

    fn parse(raw: &str) -> Result<Self, String> {
        let value: serde_json::Value =
            serde_json::from_str(raw).map_err(|e| format!("迁移 lockfile JSON 无效: {e}"))?;
        let schema_version = value["schema_version"]
            .as_i64()
            .ok_or("迁移 lockfile 缺少 schema_version")?;
        let entries = value["migrations"]
            .as_array()
            .ok_or("迁移 lockfile 缺少 migrations 数组")?;
        let mut migrations = Vec::with_capacity(entries.len());
        let mut previous = 0;
        for entry in entries {
            let filename = entry["filename"]
                .as_str()
                .ok_or("迁移 lockfile 条目缺少 filename")?
                .to_string();
            let version = entry["version"].as_i64().ok_or("迁移条目缺少 version")?;
            let checksum = entry["checksum"].as_str().ok_or("迁移条目缺少 checksum")?;
            if version < previous
                || migrations
                    .iter()
                    .any(|m: &MigrationEntry| m.filename == filename)
                || std::path::Path::new(&filename)
                    .file_name()
                    .map(|n| n.to_string_lossy())
                    != Some(std::borrow::Cow::Borrowed(filename.as_str()))
                || checksum.len() != 64
                || !checksum.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(format!("迁移 lockfile 顺序、身份或校验和无效: {filename}"));
            }
            migrations.push(MigrationEntry {
                version,
                filename,
                checksum: checksum.to_string(),
            });
            previous = version;
        }
        if migrations.last().map(|m| m.version) != Some(schema_version) {
            return Err("schema_version 与最后一条迁移不一致".into());
        }
        Ok(Self {
            schema_version,
            migrations,
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct HistoryRow {
    version: i64,
    filename: String,
    checksum: String,
    status: String,
}

pub async fn verify(pool: &sqlx::MySqlPool, manifest: &Manifest) -> Result<(), String> {
    let rows = sqlx::query_as::<_, HistoryRow>(
        "SELECT version,filename,checksum,status FROM schema_migration ORDER BY version,filename",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("读取 schema_migration 失败: {e}"))?;
    let expected: std::collections::HashMap<&str, &MigrationEntry> = manifest
        .migrations
        .iter()
        .map(|entry| (entry.filename.as_str(), entry))
        .collect();
    for row in &rows {
        match expected.get(row.filename.as_str()) {
            None => return Err(format!("数据库存在未知迁移: {}", row.filename)),
            Some(_) if row.status != "applied" => {
                return Err(format!("迁移未成功应用: {}", row.filename))
            }
            Some(entry) if row.version != entry.version || row.checksum != entry.checksum => {
                return Err(format!("迁移校验和不匹配: {}", row.filename))
            }
            _ => {}
        }
    }
    let applied: std::collections::HashSet<&str> =
        rows.iter().map(|r| r.filename.as_str()).collect();
    for entry in &manifest.migrations {
        if !applied.contains(entry.filename.as_str()) {
            return Err(format!("数据库缺少迁移: {}", entry.filename));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_repeated_filename_and_bad_order() {
        assert!(Manifest::parse(r#"{"schema_version":2,"migrations":[{"version":1,"filename":"0001_a.sql","checksum":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},{"version":1,"filename":"0001_a.sql","checksum":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}"#).is_err());
        assert!(Manifest::parse(r#"{"schema_version":2,"migrations":[{"version":2,"filename":"0002_b.sql","checksum":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},{"version":1,"filename":"0001_a.sql","checksum":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}"#).is_err());
    }
}
