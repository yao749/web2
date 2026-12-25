//! 上网控制接口。
//!
//! 教师端接口走 Bearer 教师会话；设备侧接口只认设备密钥，用于交换机/路由器
//! 上的 Agent 轮询策略。JSON 形态只在本层组装，应用层不感知 HTTP。

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use application::network::{
    DevicePolicyResult, NetworkConfigInput, NetworkConfigResult, NetworkOverviewResult,
    NetworkRuleInput, NetworkRuleResult, NetworkTargetInput,
};

use crate::error::ApiError;
use crate::middleware::Teacher;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct ConfigBody {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    poll_interval_sec: Option<u32>,
    #[serde(default)]
    default_allow: Option<bool>,
    #[serde(default)]
    device_key: Option<String>,
}

impl From<ConfigBody> for NetworkConfigInput {
    fn from(b: ConfigBody) -> Self {
        Self {
            enabled: b.enabled,
            device_name: b.device_name,
            poll_interval_sec: b.poll_interval_sec,
            default_allow: b.default_allow,
            device_key: b.device_key,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct TargetBody {
    target_type: String,
    target: String,
    #[serde(default)]
    label: String,
}

#[derive(Debug, Deserialize)]
pub struct RuleBody {
    targets: Vec<TargetBody>,
    allow: bool,
    #[serde(default)]
    duration_min: Option<i64>,
    #[serde(default)]
    reason: String,
}

impl From<RuleBody> for NetworkRuleInput {
    fn from(b: RuleBody) -> Self {
        Self {
            targets: b
                .targets
                .into_iter()
                .map(|t| NetworkTargetInput {
                    target_type: t.target_type,
                    target: t.target,
                    label: t.label,
                })
                .collect(),
            allow: b.allow,
            duration_min: b.duration_min,
            reason: b.reason,
        }
    }
}

fn config_json(c: &NetworkConfigResult) -> Value {
    json!({
        "enabled": c.enabled,
        "device_name": c.device_name,
        "device_key": c.device_key_once,
        "has_device_key": c.has_device_key,
        "poll_interval_sec": c.poll_interval_sec,
        "default_allow": c.default_allow,
    })
}

fn rule_json(r: &NetworkRuleResult) -> Value {
    json!({
        "id": r.id,
        "target_type": r.target_type,
        "target": r.target,
        "label": r.label,
        "allow": r.allow,
        "reason": r.reason,
        "expires_at": r.expires_at,
        "created_at": r.created_at,
        "revoked_at": r.revoked_at,
        "active": r.active,
    })
}

fn overview_json(o: &NetworkOverviewResult) -> Value {
    json!({
        "config": config_json(&o.config),
        "rules": o.rules.iter().map(rule_json).collect::<Vec<_>>(),
        "active_count": o.active_count,
    })
}

fn policy_json(p: &DevicePolicyResult) -> Value {
    json!({
        "enabled": p.enabled,
        "device_name": p.device_name,
        "default_allow": p.default_allow,
        "poll_interval_sec": p.poll_interval_sec,
        "generated_at": p.generated_at,
        "rules": p.rules.iter().map(rule_json).collect::<Vec<_>>(),
    })
}

/// GET /api/teacher/network/overview
pub async fn overview(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let data = st.network.overview(&t).await?;
    Ok(Json(overview_json(&data)))
}

/// GET /api/teacher/network/config
pub async fn get_config(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let data = st.network.get_config(&t).await?;
    Ok(Json(config_json(&data)))
}

/// PUT /api/teacher/network/config
pub async fn save_config(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Json(input): Json<ConfigBody>,
) -> Result<Json<Value>, ApiError> {
    let data = st.network.save_config(&t, input.into()).await?;
    Ok(Json(config_json(&data)))
}

/// GET /api/teacher/network/rules
pub async fn list_rules(
    State(st): State<AppState>,
    Teacher(t): Teacher,
) -> Result<Json<Value>, ApiError> {
    let data = st.network.list_rules(&t).await?;
    Ok(Json(
        json!({ "rules": data.iter().map(rule_json).collect::<Vec<_>>() }),
    ))
}

/// POST /api/teacher/network/rules
pub async fn create_rules(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Json(input): Json<RuleBody>,
) -> Result<Json<Value>, ApiError> {
    let data = st.network.create_rules(&t, input.into()).await?;
    Ok(Json(
        json!({ "rules": data.iter().map(rule_json).collect::<Vec<_>>() }),
    ))
}

/// POST /api/teacher/network/rules/:id/revoke
pub async fn revoke_rule(
    State(st): State<AppState>,
    Teacher(t): Teacher,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    st.network.revoke_rule(&t, &id).await?;
    Ok(Json(json!({ "ok": true })))
}

/// GET /api/network/policy —— 设备密钥仅认 X-Network-Key 头。
/// 不再兼容 ?key= query：query 会进访问日志，泄漏设备密钥。
pub async fn device_policy(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let key = headers
        .get("x-network-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    let data = st.network.device_policy(key).await?;
    Ok(Json(policy_json(&data)))
}
