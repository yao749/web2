#!/usr/bin/env bash
# Web2 日志与慢查询清理（每天一次）：慢查询表超阈值/超 7 天先归档 Top 20 再 TRUNCATE，Docker 容器日志超 100MB 截断，journal 超 300MB 回收。
set -euo pipefail

MYSQL_CONTAINER="${WEB2_MYSQL_CONTAINER:-web2-mysql-1}"
STATE_DIR="${WEB2_MONITOR_DIR:-/opt/web2/monitor}"
SLOW_KEEP_DAYS="${WEB2_SLOW_LOG_KEEP_DAYS:-7}"
SLOW_MAX_ROWS="${WEB2_SLOW_LOG_MAX_ROWS:-50000}"
DOCKER_LOG_MAX_MB="${WEB2_DOCKER_LOG_MAX_MB:-100}"
JOURNAL_MAX_MB="${WEB2_JOURNAL_MAX_MB:-200}"

mkdir -p "$STATE_DIR"
STAMP="$(date -Is)"
mysql_q() {
  docker exec "$MYSQL_CONTAINER" sh -c 'exec mysql -uroot -p"$MYSQL_ROOT_PASSWORD" -N -B "$@"' sh "$@"
}

# 1) mysql.slow_log
SLOW_COUNT="$(mysql_q -e "SELECT COUNT(*) FROM mysql.slow_log" 2>/dev/null || echo 0)"
SLOW_OLDEST_H="$(mysql_q -e "SELECT IFNULL(TIMESTAMPDIFF(HOUR, MIN(start_time), NOW()), 0) FROM mysql.slow_log" 2>/dev/null || echo 0)"
[ -z "$SLOW_COUNT" ] && SLOW_COUNT=0
[ -z "$SLOW_OLDEST_H" ] && SLOW_OLDEST_H=0
if [ "$SLOW_COUNT" -ge "$SLOW_MAX_ROWS" ] || [ "$SLOW_OLDEST_H" -ge $((SLOW_KEEP_DAYS * 24)) ]; then
  SUMMARY="$STATE_DIR/slow-log-summary.log"
  {
    echo "===== $STAMP slow_log rows=$SLOW_COUNT oldest_hours=$SLOW_OLDEST_H ====="
    mysql_q -e "SELECT start_time, query_time, rows_examined, LEFT(REPLACE(sql_text, '\n', ' '), 300) FROM mysql.slow_log ORDER BY query_time DESC LIMIT 20" 2>/dev/null || true
  } >> "$SUMMARY"
  mysql_q -e "TRUNCATE TABLE mysql.slow_log" 2>/dev/null || true
  echo "[$STAMP] slow_log truncated rows=$SLOW_COUNT oldest_hours=$SLOW_OLDEST_H summary=$SUMMARY"
else
  echo "[$STAMP] slow_log kept rows=$SLOW_COUNT oldest_hours=$SLOW_OLDEST_H"
fi

# 2) Docker 容器日志（不删除文件，避免容器仍持有旧 fd；安全截断到 0）
TRUNCATED=0
while IFS= read -r log; do
  size_bytes="$(stat -c %s "$log" 2>/dev/null || echo 0)"
  if [ "$size_bytes" -gt $((DOCKER_LOG_MAX_MB * 1024 * 1024)) ]; then
    echo "[$STAMP] truncate docker log bytes=$size_bytes path=$log"
    : > "$log"
    TRUNCATED=$((TRUNCATED + 1))
  fi
done < <(find /var/lib/docker/containers -name '*-json.log' -type f 2>/dev/null)
echo "[$STAMP] docker logs truncated=$TRUNCATED threshold=${DOCKER_LOG_MAX_MB}MB"

# 3) systemd journal 体积控制（journalctl 存在且超阈值时回收）
if command -v journalctl >/dev/null 2>&1; then
  J_BYTES="$(journalctl --disk-usage 2>/dev/null | grep -oE '[0-9.]+[KMGTP]?' | tail -1 || true)"
  J_SIZE="$(journalctl --disk-usage 2>/dev/null | grep -oE 'take up [0-9.]+[KMGTP]?' | awk '{print $3}' || true)"
  if command -v numfmt >/dev/null 2>&1 && [ -n "$J_SIZE" ]; then
    J_MB=$(( $(numfmt --from=auto "$J_SIZE" 2>/dev/null || echo 0) / 1024 / 1024 ))
    if [ "$J_MB" -gt $((JOURNAL_MAX_MB + 100)) ]; then
      journalctl --vacuum-size="${JOURNAL_MAX_MB}M" >/dev/null 2>&1 || true
      echo "[$STAMP] journal vacuumed from=${J_MB}MB to=${JOURNAL_MAX_MB}MB"
    fi
  fi
fi