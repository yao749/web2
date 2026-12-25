//! 上网控制应用服务。
//!
//! 教师只维护目标（MAC/IP）与允许/禁止规则；设备侧 Agent 用设备密钥轮询策略。
//! 应用层只返回内部结果对象，JSON/HTTP 形态由接口层 DTO 负责。

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use domain::error::{DomainError, DomainResult};
use domain::network::{
    NetworkAccessRule, NetworkControlConfig, DEFAULT_POLL_INTERVAL_SEC, MAX_RULE_MINUTES,
    MAX_RULE_TARGETS,
};
use domain::ports::SecretFingerprint;
use domain::repository::NetworkControlRepository;
use domain::user::TeacherAccount;

pub struct NetworkControlService {
    repo: Arc<dyn NetworkControlRepository>,
    fingerprint: Arc<dyn SecretFingerprint>,
}

#[derive(Debug, Clone)]
pub struct NetworkConfigInput {
    pub enabled: bool,
    pub device_name: String,
    pub poll_interval_sec: Option<u32>,
    pub default_allow: Option<bool>,
    /// 留空表示沿用旧密钥；从未配置过则自动生成。
    pub device_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NetworkTargetInput {
    pub target_type: String,
    pub target: String,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct NetworkRuleInput {
    pub targets: Vec<NetworkTargetInput>,
    pub allow: bool,
    pub duration_min: Option<i64>,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct NetworkConfigResult {
    pub enabled: bool,
    pub device_name: String,
    pub poll_interval_sec: u32,
    pub default_allow: bool,
    /// 仅新建/轮换密钥时返回一次明文；日常读取为空。
    pub device_key_once: Option<String>,
    pub has_device_key: bool,
}

#[derive(Debug, Clone)]
pub struct NetworkRuleResult {
    pub id: String,
    pub target_type: String,
    pub target: String,
    pub label: String,
    pub allow: bool,
    pub reason: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub active: bool,
}

impl NetworkRuleResult {
    fn from_rule(rule: &NetworkAccessRule, now: DateTime<Utc>) -> Self {
        Self {
            id: rule.id.clone(),
            target_type: rule.target_type.clone(),
            target: rule.target.clone(),
            label: rule.label.clone(),
            allow: rule.allow,
            reason: rule.reason.clone(),
            expires_at: rule.expires_at,
            created_at: rule.created_at,
            revoked_at: rule.revoked_at,
            active: rule.is_active(now),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NetworkOverviewResult {
    pub config: NetworkConfigResult,
    pub rules: Vec<NetworkRuleResult>,
    pub active_count: usize,
}

#[derive(Debug, Clone)]
pub struct DevicePolicyResult {
    pub enabled: bool,
    pub device_name: String,
    pub default_allow: bool,
    pub poll_interval_sec: u32,
    pub generated_at: DateTime<Utc>,
    pub rules: Vec<NetworkRuleResult>,
}

impl NetworkControlService {
    pub fn new(
        repo: Arc<dyn NetworkControlRepository>,
        fingerprint: Arc<dyn SecretFingerprint>,
    ) -> Self {
        Self { repo, fingerprint }
    }

    fn config_result(
        &self,
        cfg: &NetworkControlConfig,
        key_once: Option<String>,
    ) -> NetworkConfigResult {
        NetworkConfigResult {
            enabled: cfg.enabled,
            device_name: cfg.device_name.clone(),
            poll_interval_sec: cfg.poll_interval_sec,
            default_allow: cfg.default_allow,
            device_key_once: key_once,
            has_device_key: cfg.has_device_key || !cfg.device_key.trim().is_empty(),
        }
    }

    async fn load_config(&self, teacher: &TeacherAccount) -> DomainResult<NetworkControlConfig> {
        Ok(self
            .repo
            .load_config(teacher.id.as_str())
            .await?
            .unwrap_or_default())
    }

    pub async fn overview(&self, teacher: &TeacherAccount) -> DomainResult<NetworkOverviewResult> {
        let cfg = self.load_config(teacher).await?;
        let now = Utc::now();
        let rules = self
            .repo
            .list_rules(teacher.id.as_str(), 100)
            .await?
            .iter()
            .map(|r| NetworkRuleResult::from_rule(r, now))
            .collect::<Vec<_>>();
        let active_count = rules.iter().filter(|r| r.active).count();
        Ok(NetworkOverviewResult {
            config: self.config_result(&cfg, None),
            rules,
            active_count,
        })
    }

    pub async fn get_config(&self, teacher: &TeacherAccount) -> DomainResult<NetworkConfigResult> {
        let cfg = self.load_config(teacher).await?;
        Ok(self.config_result(&cfg, None))
    }

    pub async fn save_config(
        &self,
        teacher: &TeacherAccount,
        input: NetworkConfigInput,
    ) -> DomainResult<NetworkConfigResult> {
        let old = self.load_config(teacher).await?;
        let mut key_once = None;
        let key_hash = match input.device_key {
            Some(k) if !k.trim().is_empty() => {
                let raw = k.trim().to_string();
                domain::network::validate_device_key(&raw)?;
                key_once = Some(raw.clone());
                self.fingerprint.fingerprint(&raw)
            }
            _ if old.has_device_key => {
                // 已有指纹就沿用；仓储在空哈希时不覆盖旧 device_key_hash。
                String::new()
            }
            _ => {
                let raw = uuid::Uuid::new_v4().simple().to_string();
                key_once = Some(raw.clone());
                self.fingerprint.fingerprint(&raw)
            }
        };
        if input.enabled && key_hash.is_empty() && !old.has_device_key {
            return Err(DomainError::invalid("启用上网控制前必须生成设备密钥"));
        }
        let cfg = NetworkControlConfig {
            enabled: input.enabled,
            device_name: input.device_name.trim().to_string(),
            device_key: key_once.clone().unwrap_or_default(),
            has_device_key: old.has_device_key || key_once.is_some(),
            poll_interval_sec: input
                .poll_interval_sec
                .unwrap_or(if old.poll_interval_sec == 0 {
                    DEFAULT_POLL_INTERVAL_SEC
                } else {
                    old.poll_interval_sec
                }),
            default_allow: input.default_allow.unwrap_or(old.default_allow),
        };
        cfg.validate()?;
        self.repo
            .save_config(teacher.id.as_str(), &cfg, &key_hash)
            .await?;
        Ok(self.config_result(&cfg, key_once))
    }

    pub async fn list_rules(
        &self,
        teacher: &TeacherAccount,
    ) -> DomainResult<Vec<NetworkRuleResult>> {
        let now = Utc::now();
        let rules = self.repo.list_rules(teacher.id.as_str(), 200).await?;
        Ok(rules
            .iter()
            .map(|r| NetworkRuleResult::from_rule(r, now))
            .collect())
    }

    pub async fn create_rules(
        &self,
        teacher: &TeacherAccount,
        input: NetworkRuleInput,
    ) -> DomainResult<Vec<NetworkRuleResult>> {
        if input.targets.is_empty() {
            return Err(DomainError::invalid("至少提供一个 MAC 或 IP 目标"));
        }
        if input.targets.len() > MAX_RULE_TARGETS {
            return Err(DomainError::invalid(format!(
                "单次最多控制 {MAX_RULE_TARGETS} 个目标"
            )));
        }
        let minutes = input.duration_min.unwrap_or(60);
        if !(1..=MAX_RULE_MINUTES).contains(&minutes) {
            return Err(DomainError::invalid(format!(
                "生效时长需在 1~{MAX_RULE_MINUTES} 分钟之间"
            )));
        }

        let now = Utc::now();
        // 快速失败：领域冲突判断。并发下仍可能穿过，最终由仓储唯一索引兜底。
        let active = self
            .repo
            .list_active_rules(teacher.id.as_str(), now, 1000)
            .await?;

        let mut seen = std::collections::HashSet::new();
        let mut rules = Vec::with_capacity(input.targets.len());
        for item in input.targets {
            let (target_type, target) =
                domain::network::normalize_target(&item.target_type, &item.target)?;
            if !seen.insert((target_type.clone(), target.clone())) {
                continue;
            }
            let candidate = NetworkAccessRule::new(
                uuid::Uuid::new_v4().simple().to_string(),
                teacher.id.as_str().to_string(),
                &target_type,
                &target,
                &item.label,
                input.allow,
                &input.reason,
                Some(now + Duration::minutes(minutes)),
                now,
            )?;
            if active.iter().any(|r| candidate.conflicts_with(r, now)) {
                return Err(DomainError::conflict(format!(
                    "{target} 已有生效规则，请先撤销后再下发"
                )));
            }
            rules.push(candidate);
        }
        if rules.is_empty() {
            return Err(DomainError::invalid("没有可下发的有效目标"));
        }
        self.repo.insert_rules(&rules).await?;
        Ok(rules
            .iter()
            .map(|r| NetworkRuleResult::from_rule(r, now))
            .collect())
    }

    pub async fn revoke_rule(&self, teacher: &TeacherAccount, id: &str) -> DomainResult<()> {
        let ok = self
            .repo
            .revoke_rule(id.trim(), teacher.id.as_str(), Utc::now())
            .await?;
        if !ok {
            return Err(DomainError::NotFound);
        }
        Ok(())
    }

    /// 设备侧拉取策略。密钥即身份，不依赖教师登录态。
    pub async fn device_policy(&self, device_key: &str) -> DomainResult<DevicePolicyResult> {
        let key = device_key.trim();
        if key.is_empty() {
            return Err(DomainError::Forbidden);
        }
        let hash = self.fingerprint.fingerprint(key);
        let (teacher_id, cfg) = self
            .repo
            .find_config_by_key_hash(&hash)
            .await?
            .ok_or(DomainError::Forbidden)?;
        let now = Utc::now();
        if !cfg.enabled {
            return Ok(DevicePolicyResult {
                enabled: false,
                device_name: cfg.device_name,
                default_allow: true,
                poll_interval_sec: cfg.poll_interval_sec,
                generated_at: now,
                rules: Vec::new(),
            });
        }
        let rules = self.repo.list_active_rules(&teacher_id, now, 1000).await?;
        Ok(DevicePolicyResult {
            enabled: true,
            device_name: cfg.device_name,
            default_allow: cfg.default_allow,
            poll_interval_sec: cfg.poll_interval_sec,
            generated_at: now,
            rules: rules
                .iter()
                .map(|r| NetworkRuleResult::from_rule(r, now))
                .collect(),
        })
    }
}
