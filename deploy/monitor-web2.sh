#!/usr/bin/env bash
# Web2 轻量监控：健康检查、Docker 服务、判题 worker 心跳/队列/预热池、内存、磁盘、容器日志。
# 每分钟 5 次由 cron 调用；状态写入 /opt/web2/monitor/status.json，异常时退出码 1 并可选推送到 WEB2_ALERT_WEBHOOK。
set -uo pipefail

STATE_DIR="${WEB2_MONITOR_DIR:-/opt/web2/monitor}"
HEALTH_URL="${WEB2_HEALTH_URL:-http://127.0.0.1:9005/api/health}"
HEARTBEAT="${WEB2_WORKER_HEARTBEAT:-/opt/web2/web2/judge-worker/logs/worker-heartbeat.json}"
MYSQL_CONTAINER="${WEB2_MYSQL_CONTAINER:-web2-mysql-1}"
CUR_DIR="${WEB2_COMPOSE_DIR:-/opt/web2/web2/deploy}"
[ -f /etc/web2/monitor.env ] && . /etc/web2/monitor.env

mkdir -p "$STATE_DIR"
ALERTS=()
WARNINGS=()
add_alert() { ALERTS+=("$1"); }
add_warn() { WARNINGS+=("$1"); }

json_escape() {
  printf '%s' "$1" | tr '\n\r\t' '   ' | sed 's/\\/\\\\/g; s/"/\\"/g'
}

# 1) HTTP 健康检查（含数据库 ready）
HEALTH_FILE="$(mktemp)"
HTTP_CODE="$(curl -sS --max-time 8 -o "$HEALTH_FILE" -w '%{http_code}' "$HEALTH_URL" 2>/dev/null || true)"
HEALTH_BODY="$(head -c 500 "$HEALTH_FILE" 2>/dev/null || true)"
rm -f "$HEALTH_FILE"
if [ "$HTTP_CODE" != "200" ]; then
  add_alert "http_health_$HTTP_CODE"
elif ! printf '%s' "$HEALTH_BODY" | grep -q '"ok":true'; then
  add_alert "health_not_ok"
elif ! printf '%s' "$HEALTH_BODY" | grep -q '"database":"ready"'; then
  add_alert "database_not_ready"
fi

# 2) 核心容器
RUNNING_NAMES="$(docker ps --format '{{.Names}}' 2>/dev/null || true)"
for name in web2-course-service-1 web2-web-1 web2-mysql-1; do
  if ! printf '%s\n' "$RUNNING_NAMES" | grep -qx "$name"; then
    add_alert "container_down_$name"
  fi
done
MYSQL_HEALTH="$(docker inspect -f '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "$MYSQL_CONTAINER" 2>/dev/null || echo missing)"
[ "$MYSQL_HEALTH" = "healthy" ] || add_alert "mysql_health_$MYSQL_HEALTH"

# 3) 判题 worker 进程与心跳
if ! systemctl is-active --quiet web2-judge-worker; then
  add_alert "judge_worker_inactive"
fi
HB_AGE="999999"
HB_RUNNING="unknown"
if [ -f "$HEARTBEAT" ]; then
  HB_INFO="$(python3 - "$HEARTBEAT" <<'PY' 2>/dev/null || true
import json, sys, time
try:
    d = json.load(open(sys.argv[1], encoding="utf-8"))
    print(f"{max(0.0, time.time() - float(d.get('time') or 0)):.0f} {bool(d.get('running'))}")
except Exception:
    print("999999 unknown")
PY
)"
  [ -n "$HB_INFO" ] && read -r HB_AGE HB_RUNNING <<< "$HB_INFO"
  if [ "$HB_RUNNING" = "True" ] && [ "$HB_AGE" -le 90 ]; then :; else
    add_alert "judge_worker_heartbeat_stale_${HB_AGE}s"
  fi
else
  add_alert "judge_worker_heartbeat_missing"
fi

# 4) 判题队列积压与僵死租约
QUEUED=0; RUNNING=0; STUCK=0
Q_OUT="$(docker exec "$MYSQL_CONTAINER" sh -c 'exec mysql -uroot -p"$MYSQL_ROOT_PASSWORD" -N -B -e "SELECT (SELECT COUNT(*) FROM web2.programming_submission WHERE status=\"QUEUED\"), (SELECT COUNT(*) FROM web2.programming_submission WHERE status=\"RUNNING\"), (SELECT COUNT(*) FROM web2.programming_submission WHERE status=\"RUNNING\" AND lease_until < DATE_SUB(UTC_TIMESTAMP(), INTERVAL 60 SECOND))"' 2>/dev/null || true)"
if [ -n "$Q_OUT" ]; then
  IFS=$'\t' read -r QUEUED RUNNING STUCK <<< "$Q_OUT"
  [ "$QUEUED" -gt 30 ] 2>/dev/null && add_alert "judge_queue_backlog_${QUEUED}"
  [ "$STUCK" -gt 0 ] 2>/dev/null && add_alert "judge_stuck_running_${STUCK}"
else
  add_alert "judge_queue_query_failed"
  QUEUED=0; RUNNING=0; STUCK=0
fi

# 5) 预热容器池
POOL_COUNT="$(docker ps --filter 'name=judge_pool_' --format '{{.Names}}' 2>/dev/null | wc -l | tr -d ' ')"
if [ "$POOL_COUNT" -eq 0 ]; then
  add_warn "judge_pool_empty"
elif [ "$POOL_COUNT" -lt 3 ]; then
  add_warn "judge_pool_${POOL_COUNT}_of_3"
fi

# 6) 内存/磁盘
MEM_TOTAL_KB="$(awk '/^MemTotal:/{print $2}' /proc/meminfo)"
MEM_AVAIL_KB="$(awk '/^MemAvailable:/{print $2}' /proc/meminfo)"
MEM_AVAIL_MB=$(( MEM_AVAIL_KB / 1024 ))
MEM_TOTAL_MB=$(( MEM_TOTAL_KB / 1024 ))
MEM_PCT=$(( MEM_AVAIL_KB * 100 / (MEM_TOTAL_KB > 0 ? MEM_TOTAL_KB : 1) ))
[ "$MEM_AVAIL_KB" -lt 100000 ] && add_alert "memory_low_${MEM_AVAIL_MB}MB"
[ "$MEM_AVAIL_KB" -ge 100000 ] && [ "$MEM_AVAIL_KB" -lt 180000 ] && add_warn "memory_tight_${MEM_AVAIL_MB}MB"

DISK_PCT="$(df -P / | awk 'NR==2{gsub(/%/,"",$5); print $5}')"
[ "$DISK_PCT" -ge 88 ] && add_alert "disk_${DISK_PCT}pct"
[ "$DISK_PCT" -ge 80 ] && [ "$DISK_PCT" -lt 88 ] && add_warn "disk_${DISK_PCT}pct"

# 7) 容器日志体积、慢查询条数
LOG_BYTES="$(find /var/lib/docker/containers -name '*-json.log' -type f -printf '%s\n' 2>/dev/null | awk '{s+=$1} END{print s+0}')"
LOG_MB=$(( LOG_BYTES / 1024 / 1024 ))
[ "$LOG_MB" -gt 300 ] && add_warn "docker_logs_${LOG_MB}MB"

SLOW_COUNT="$(docker exec "$MYSQL_CONTAINER" sh -c 'exec mysql -uroot -p"$MYSQL_ROOT_PASSWORD" -N -B -e "SELECT COUNT(*) FROM mysql.slow_log"' 2>/dev/null || echo 0)"
[ -z "$SLOW_COUNT" ] && SLOW_COUNT=0

NOW="$(date -Is)"
OK=true
[ "${#ALERTS[@]}" -gt 0 ] && OK=false
ALERTS_JSON=""; WARNINGS_JSON=""
for x in "${ALERTS[@]:-}"; do [ -n "$x" ] && ALERTS_JSON="${ALERTS_JSON:+$ALERTS_JSON,}\"$(json_escape "$x")\""; done
for x in "${WARNINGS[@]:-}"; do [ -n "$x" ] && WARNINGS_JSON="${WARNINGS_JSON:+$WARNINGS_JSON,}\"$(json_escape "$x")\""; done
TMP_STATUS="$STATE_DIR/.status.$$.json"
cat > "$TMP_STATUS" <<EOF
{"time":"$NOW","ok":$OK,"alerts":[$ALERTS_JSON],"warnings":[$WARNINGS_JSON],"metrics":{"http_code":"$HTTP_CODE","mem_available_mb":$MEM_AVAIL_MB,"mem_total_mb":$MEM_TOTAL_MB,"mem_available_pct":$MEM_PCT,"disk_used_pct":$DISK_PCT,"worker_heartbeat_age_s":$HB_AGE,"worker_running":"$HB_RUNNING","queue_queued":$QUEUED,"queue_running":$RUNNING,"queue_stuck":$STUCK,"pool_containers":$POOL_COUNT,"docker_logs_mb":$LOG_MB,"slow_log_rows":$SLOW_COUNT}}
EOF
mv "$TMP_STATUS" "$STATE_DIR/status.json"
chmod 644 "$STATE_DIR/status.json"

printf '[%s] ok=%s alerts=%s warnings=%s mem_avail=%sMB(%s%%) disk=%s%% queue=%s/%s stuck=%s hb_age=%ss pool=%s slowlog=%s\n' \
  "$NOW" "$OK" "${ALERTS[*]:-none}" "${WARNINGS[*]:-none}" \
  "$MEM_AVAIL_MB" "$MEM_PCT" "$DISK_PCT" "$QUEUED" "$RUNNING" "$STUCK" "$HB_AGE" "$POOL_COUNT" "$SLOW_COUNT"

if [ "${#ALERTS[@]}" -gt 0 ]; then
  command -v logger >/dev/null 2>&1 && logger -t web2-monitor "ALERT ${ALERTS[*]}"
  if [ -n "${WEB2_ALERT_WEBHOOK:-}" ]; then
    PAYLOAD="{\"title\":\"Web2 服务器告警\",\"alerts\":[$ALERTS_JSON],\"warnings\":[$WARNINGS_JSON],\"time\":\"$NOW\",\"metrics\":{\"mem_available_mb\":$MEM_AVAIL_MB,\"disk_used_pct\":$DISK_PCT,\"queue_queued\":$QUEUED,\"worker_heartbeat_age_s\":$HB_AGE}}"
    curl -sS --max-time 6 -H 'Content-Type: application/json' -X POST -d "$PAYLOAD" "$WEB2_ALERT_WEBHOOK" >/dev/null 2>&1 || true
  fi
  exit 1
fi
exit 0