#!/usr/bin/env bash
# Web2 自动备份 + 每日恢复验证：MySQL dump、上传文件卷、部署配置；备份目录仅 root 可读。
set -euo pipefail
umask 077

BACKUP_ROOT="${WEB2_BACKUP_ROOT:-/opt/web2/backups/auto}"
KEEP_DAYS="${WEB2_BACKUP_KEEP_DAYS:-14}"
MYSQL_CONTAINER="${WEB2_MYSQL_CONTAINER:-web2-mysql-1}"
DB_NAME="${WEB2_DB_NAME:-web2}"
UPLOAD_VOLUME="${WEB2_UPLOAD_VOLUME:-web2_course-uploads}"
COMPOSE_DIR="${WEB2_COMPOSE_DIR:-/opt/web2/web2/deploy}"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"

if ! [[ "$DB_NAME" =~ ^[A-Za-z0-9_]+$ ]]; then
  echo "[$(date -Is)] invalid DB_NAME: $DB_NAME" >&2
  exit 2
fi

mkdir -p "$BACKUP_ROOT"
chmod 700 "$BACKUP_ROOT"
LOCK="$BACKUP_ROOT/.lock"
if ! mkdir "$LOCK" 2>/dev/null; then
  echo "[$(date -Is)] previous backup still running, skip"
  exit 0
fi

TMP="$BACKUP_ROOT/.tmp-${STAMP}-$$"
FINAL="$BACKUP_ROOT/$STAMP"
CHECK_DB="web2_restore_check_$$"
mkdir -p "$TMP/config" "$TMP/config/systemd" "$TMP/config/worker"

mysql_exec() {
  docker exec -i "$MYSQL_CONTAINER" sh -c 'exec mysql -uroot -p"$MYSQL_ROOT_PASSWORD" "$@"' sh "$@"
}
mysql_query() {
  docker exec "$MYSQL_CONTAINER" sh -c 'exec mysql -uroot -p"$MYSQL_ROOT_PASSWORD" -N -B "$@"' sh "$@"
}
cleanup() {
  mysql_exec -e "DROP DATABASE IF EXISTS \`$CHECK_DB\`" >/dev/null 2>&1 || true
  rm -rf "$TMP"
  rmdir "$LOCK" 2>/dev/null || true
}
trap cleanup EXIT

echo "[$(date -Is)] backup start db=$DB_NAME volume=$UPLOAD_VOLUME"

# 1) MySQL 逻辑备份（一致性快照、routine/trigger）
docker exec "$MYSQL_CONTAINER" sh -c '
  exec mysqldump -uroot -p"$MYSQL_ROOT_PASSWORD" --single-transaction --quick \
    --routines --triggers --events --default-character-set=utf8mb4 "$0"
' "$DB_NAME" 2>"$TMP/mysqldump.err" | gzip -9 > "$TMP/db.sql.gz"
rm -f "$TMP/mysqldump.err"
gzip -t "$TMP/db.sql.gz"
DB_BYTES="$(stat -c %s "$TMP/db.sql.gz")"
if [ "$DB_BYTES" -lt 1024 ]; then
  echo "[$(date -Is)] db dump suspiciously small: $DB_BYTES bytes" >&2
  exit 1
fi

# 2) 上传文件卷（docker volume web2_course-uploads）
VOL_PATH="/var/lib/docker/volumes/${UPLOAD_VOLUME}/_data"
if [ -d "$VOL_PATH" ]; then
  tar -C "$VOL_PATH" -czf "$TMP/uploads.tar.gz" .
else
  tar -czf "$TMP/uploads.tar.gz" -T /dev/null
fi
tar -tzf "$TMP/uploads.tar.gz" >/dev/null
UPLOAD_ENTRIES="$(tar -tzf "$TMP/uploads.tar.gz" | grep -vc '^\.\{0,1\}/\{0,1\}$' || true)"

# 3) 部署配置（含密钥，目录 700 仅 root）
[ -f "$COMPOSE_DIR/docker-compose.yml" ] && cp "$COMPOSE_DIR/docker-compose.yml" "$TMP/config/docker-compose.yml"
[ -f "$COMPOSE_DIR/.env" ] && cp "$COMPOSE_DIR/.env" "$TMP/config/deploy.env"
[ -f /etc/systemd/system/web2-judge-worker.service ] && cp /etc/systemd/system/web2-judge-worker.service "$TMP/config/systemd/"
[ -f /etc/web2/judge-worker.env ] && cp /etc/web2/judge-worker.env "$TMP/config/worker/"
tar -C "$TMP/config" -czf "$TMP/config.tar.gz" .
rm -rf "$TMP/config"

# 4) 源库基线
SRC_TABLES="$(mysql_query -e "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema='$DB_NAME' AND table_type='BASE TABLE'")"
SRC_MIG="$(mysql_query -e "SELECT COUNT(*) FROM \`$DB_NAME\`.schema_migration")"
SRC_USERS="$(mysql_query -e "SELECT COUNT(*) FROM \`$DB_NAME\`.user")"
SRC_FILES="$(mysql_query -e "SELECT COUNT(*) FROM \`$DB_NAME\`.course_file")"

# 5) 恢复验证：灌入临时库并比对表数/迁移数/用户数，完成后删除临时库
VALIDATION="ok"
CHECK_TABLES=""
CHECK_MIG=""
CHECK_USERS=""
CHECK_FILES=""
if mysql_exec -e "CREATE DATABASE \`$CHECK_DB\` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci" >/dev/null 2>"$TMP/restore.err" \
   && gzip -dc "$TMP/db.sql.gz" | mysql_exec --default-character-set=utf8mb4 "$CHECK_DB" >/dev/null 2>>"$TMP/restore.err"; then
  CHECK_TABLES="$(mysql_query -e "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema='$CHECK_DB' AND table_type='BASE TABLE'")"
  CHECK_MIG="$(mysql_query -e "SELECT COUNT(*) FROM \`$CHECK_DB\`.schema_migration")"
  CHECK_USERS="$(mysql_query -e "SELECT COUNT(*) FROM \`$CHECK_DB\`.user")"
  CHECK_FILES="$(mysql_query -e "SELECT COUNT(*) FROM \`$CHECK_DB\`.course_file")"
  if [ "$CHECK_TABLES" != "$SRC_TABLES" ] || [ "$CHECK_MIG" != "$SRC_MIG" ] \
     || [ "$CHECK_USERS" != "$SRC_USERS" ] || [ "$CHECK_FILES" != "$SRC_FILES" ]; then
    VALIDATION="mismatch"
  fi
else
  VALIDATION="restore_failed"
fi
mysql_exec -e "DROP DATABASE IF EXISTS \`$CHECK_DB\`" >/dev/null 2>&1 || true
{
  echo "status=$VALIDATION"
  echo "checked_at=$(date -Is)"
  echo "tables_src=$SRC_TABLES tables_restored=$CHECK_TABLES"
  echo "migrations_src=$SRC_MIG migrations_restored=$CHECK_MIG"
  echo "users_src=$SRC_USERS users_restored=$CHECK_USERS"
  echo "files_src=$SRC_FILES files_restored=$CHECK_FILES"
} > "$TMP/restore-check.txt"
rm -f "$TMP/restore.err"

{
  echo "created_at=$(date -Is)"
  echo "host=$(hostname)"
  echo "stamp=$STAMP"
  echo "database=$DB_NAME"
  echo "mysql_tables=$SRC_TABLES"
  echo "schema_migrations=$SRC_MIG"
  echo "users=$SRC_USERS"
  echo "course_files=$SRC_FILES"
  echo "upload_entries=$UPLOAD_ENTRIES"
  echo "restore_check=$VALIDATION"
  echo "db_bytes=$(stat -c %s "$TMP/db.sql.gz")"
  echo "uploads_bytes=$(stat -c %s "$TMP/uploads.tar.gz")"
  echo "config_bytes=$(stat -c %s "$TMP/config.tar.gz")"
} > "$TMP/manifest.txt"
(cd "$TMP" && sha256sum db.sql.gz uploads.tar.gz config.tar.gz manifest.txt restore-check.txt > manifest.sha256)

if [ -e "$FINAL" ]; then FINAL="${FINAL}-$$"; fi
mv "$TMP" "$FINAL"
chmod 700 "$FINAL"

# 6) 只清理自动备份目录里超过保留天数的归档，不动手工备份目录
find "$BACKUP_ROOT" -mindepth 1 -maxdepth 1 -type d ! -name '.*' -mtime +"$KEEP_DAYS" -exec rm -rf -- {} +

echo "[$(date -Is)] backup done dir=$FINAL restore_check=$VALIDATION tables=$CHECK_TABLES/$SRC_TABLES migrations=$CHECK_MIG/$SRC_MIG upload_entries=$UPLOAD_ENTRIES"
if [ "$VALIDATION" != "ok" ]; then
  echo "[$(date -Is)] restore validation FAILED: $VALIDATION" >&2
  exit 1
fi