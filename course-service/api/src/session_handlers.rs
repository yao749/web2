use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::middleware::{Admin, CurrentSession, Teacher};
use crate::state::AppState;
use domain::session::UserSession;
use domain::user::Role;

const DEVICE_COOKIE: &str = "cs_device";

#[derive(Debug, Deserialize)]
pub struct SessionListQuery {
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct TrustRequest {
    #[serde(default = "default_trust_days")]
    pub days: i64,
}

fn default_trust_days() -> i64 {
    7
}

/// 从 Cookie 里读服务端签发的设备标识；格式不对就当没有。
pub fn device_id_from_cookie(headers: &HeaderMap) -> Option<String> {
    let raw = cookie_value(headers, DEVICE_COOKIE)?;
    let v = raw.trim();
    if v.is_empty() || v.len() > 64 {
        return None;
    }
    if !v
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(v.to_string())
}

pub fn new_device_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// 真实客户端 IP：优先反代覆写的 X-Real-IP，其次 X-Forwarded-For 第一跳。
/// 直连 9001 时客户端可伪造这些头，只能作为审计线索，不能当身份。
pub fn client_ip(headers: &HeaderMap) -> String {
    for name in ["x-real-ip", "x-forwarded-for"] {
        if let Some(v) = headers.get(name).and_then(|v| v.to_str().ok()) {
            let first = v.split(',').next().unwrap_or("").trim();
            if !first.is_empty() && first.len() <= 45 {
                return first.to_string();
            }
        }
    }
    "unknown".to_string()
}

pub fn user_agent(headers: &HeaderMap) -> String {
    headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim()
        .chars()
        .take(255)
        .collect()
}

/// 只做展示用的粗略设备名；不参与鉴权。
pub fn device_label(ua: &str) -> String {
    if ua.trim().is_empty() {
        return "未知设备".to_string();
    }
    let browser = if ua.contains("Edg/") {
        "Edge"
    } else if ua.contains("OPR/") || ua.contains("Opera") {
        "Opera"
    } else if ua.contains("Chrome/") && !ua.contains("Chromium") {
        "Chrome"
    } else if ua.contains("Firefox/") {
        "Firefox"
    } else if ua.contains("Safari/") && !ua.contains("Chrome") {
        "Safari"
    } else {
        "浏览器"
    };
    let os = if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("Android") {
        "Android"
    } else if ua.contains("iPhone") || ua.contains("iPad") {
        "iOS"
    } else if ua.contains("Mac OS X") {
        "macOS"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        "未知系统"
    };
    format!("{browser} on {os}")
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())?;
    raw.split(';')
        .find_map(|p| p.trim().strip_prefix(&format!("{name}=")))
        .map(str::to_string)
}

/// 学生端只显示到城市级别的粗粒度 IP，教师/管理员看完整地址。
fn mask_ip(ip: Option<&str>, viewer: Role) -> Option<String> {
    let ip = ip?;
    if viewer != Role::Student || ip == "unknown" {
        return Some(ip.to_string());
    }
    if ip.contains(':') {
        // IPv6 保留前 3 段
        let parts: Vec<&str> = ip.split(':').collect();
        return Some(format!(
            "{}::",
            parts.iter().take(3).copied().collect::<Vec<_>>().join(":")
        ));
    }
    let parts: Vec<&str> = ip.split('.').collect();
    if parts.len() == 4 {
        return Some(format!("{}.{}.x.x", parts[0], parts[1]));
    }
    Some(ip.to_string())
}

pub fn session_json(s: &UserSession, current_sid: &str, viewer: Role) -> Value {
    let now = chrono::Utc::now();
    json!({
        "sid": s.sid,
        "user_id": s.user_id.as_str(),
        "role": s.role.as_str(),
        "device_id": s.device_id,
        "device_label": s.device_label.clone().unwrap_or_else(|| "未知设备".into()),
        "ip": mask_ip(s.ip.as_deref(), viewer),
        "created_at": s.created_at.to_rfc3339(),
        "last_seen_at": s.last_seen_at.to_rfc3339(),
        "expires_at": s.expires_at.to_rfc3339(),
        "remember_me": s.remember_me,
        "trusted": s.is_trusted(now),
        "trusted_until": s.trusted_until.map(|t| t.to_rfc3339()),
        "current": s.sid == current_sid,
        "active": s.is_active(now),
    })
}

/// GET /api/me/sessions
pub async fn list_my_sessions(
    State(st): State<AppState>,
    CurrentSession {
        account,
        session_id,
    }: CurrentSession,
) -> Result<Json<Value>, ApiError> {
    let list = st.auth.list_my_sessions(&account).await?;
    Ok(Json(json!({
        "sessions": list
            .iter()
            .map(|s| session_json(s, &session_id, account.role))
            .collect::<Vec<_>>(),
        "max_devices": max_devices(account.role),
    })))
}

/// DELETE /api/me/sessions/:sid
pub async fn revoke_my_session(
    State(st): State<AppState>,
    CurrentSession {
        account,
        session_id,
    }: CurrentSession,
    Path(sid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if sid == session_id {
        return Err(ApiError(domain::error::DomainError::invalid(
            "当前设备请在退出登录里下线",
        )));
    }
    let revoked = st.auth.revoke_own_session(&account, &sid).await?;
    Ok(Json(json!({ "ok": true, "revoked": revoked })))
}

/// POST /api/me/sessions/revoke-others
pub async fn revoke_other_sessions(
    State(st): State<AppState>,
    CurrentSession {
        account,
        session_id,
    }: CurrentSession,
) -> Result<Json<Value>, ApiError> {
    let revoked = st.auth.revoke_other_sessions(&account, &session_id).await?;
    Ok(Json(json!({ "ok": true, "revoked": revoked })))
}

/// POST /api/me/sessions/:sid/trust
pub async fn trust_my_session(
    State(st): State<AppState>,
    CurrentSession { account, .. }: CurrentSession,
    Path(sid): Path<String>,
    Json(req): Json<TrustRequest>,
) -> Result<Json<Value>, ApiError> {
    let trusted = st.auth.trust_session(&account, &sid, req.days).await?;
    Ok(Json(json!({ "ok": true, "trusted": trusted })))
}

/// GET /api/schools/:school_id/sessions
pub async fn school_list_sessions(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
    Query(q): Query<SessionListQuery>,
) -> Result<Json<Value>, ApiError> {
    let list = st
        .auth
        .list_school_sessions(
            &account,
            &school_id,
            q.user_id.as_deref(),
            q.limit.unwrap_or(200),
        )
        .await?;
    Ok(Json(json!({
        "sessions": list.iter().map(|s| session_json(s, "", account.role)).collect::<Vec<_>>(),
    })))
}

/// DELETE /api/schools/:school_id/sessions/:sid
pub async fn school_revoke_session(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, sid)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let revoked = st
        .auth
        .revoke_school_session(&account, &school_id, &sid)
        .await?;
    Ok(Json(json!({ "ok": true, "revoked": revoked })))
}

/// GET /api/admin/sessions?user_id=&limit=
pub async fn admin_list_sessions(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Query(q): Query<SessionListQuery>,
) -> Result<Json<Value>, ApiError> {
    let limit = q.limit.unwrap_or(200);
    let list = st
        .auth
        .list_all_sessions(&admin, q.user_id.as_deref(), limit)
        .await?;
    Ok(Json(json!({
        "sessions": list
            .iter()
            .map(|s| session_json(s, "", admin.role))
            .collect::<Vec<_>>(),
    })))
}

/// DELETE /api/admin/sessions/:sid
pub async fn admin_revoke_session(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(sid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let revoked = st.auth.admin_revoke_session(&admin, &sid).await?;
    Ok(Json(json!({ "ok": true, "revoked": revoked })))
}

fn max_devices(role: Role) -> i64 {
    match role {
        Role::Admin => 2,
        Role::Teacher | Role::Intern => 5,
        Role::Student => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_human_readable() {
        assert_eq!(
            device_label("Mozilla/5.0 (Windows NT 10.0) Chrome/120.0"),
            "Chrome on Windows"
        );
        assert_eq!(device_label(""), "未知设备");
    }

    #[test]
    fn student_ip_is_masked() {
        assert_eq!(
            mask_ip(Some("203.0.113.20"), Role::Student).unwrap(),
            "113.65.x.x"
        );
        assert_eq!(
            mask_ip(Some("203.0.113.20"), Role::Teacher).unwrap(),
            "203.0.113.20"
        );
    }

    #[test]
    fn only_valid_device_cookie_is_accepted() {
        let mut h = HeaderMap::new();
        h.insert(
            axum::http::header::COOKIE,
            "cs_device=0123456789abcdef0123456789abcdef"
                .parse()
                .unwrap(),
        );
        assert_eq!(
            device_id_from_cookie(&h).unwrap(),
            "0123456789abcdef0123456789abcdef"
        );
        let mut bad = HeaderMap::new();
        bad.insert(
            axum::http::header::COOKIE,
            "cs_device=<script>".parse().unwrap(),
        );
        assert!(device_id_from_cookie(&bad).is_none());
    }
}
