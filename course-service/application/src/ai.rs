//! AI 解题分析用例：管理员配置接口、学生按题获取分析。
//! 只编排领域对象与端口；HTTP 调哪家接口由基础设施适配器负责。
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use domain::ai::{AiAnalyzer, AiConfig, AnalysisInput, DEFAULT_SYSTEM_PROMPT};
use domain::error::{DomainError, DomainResult};
use domain::repository::AiConfigRepository;
use domain::user::{Role, TeacherAccount};
use serde::Deserialize;

use crate::deck::DeckService;

/// 管理员保存 / 测试时提交的配置。`api_key` 留空表示沿用已存密钥。
#[derive(Debug, Deserialize)]
pub struct AiConfigInput {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub system_prompt: String,
}

/// 学生端公开状态：只暴露是否可用与模型名，绝不泄露地址 / 密钥。
#[derive(Debug, Clone, serde::Serialize)]
pub struct AiStatus {
    pub enabled: bool,
    pub model: String,
}

pub struct AiService {
    config: Arc<dyn AiConfigRepository>,
    analyzer: Arc<dyn AiAnalyzer>,
    deck: Arc<DeckService>,
    /// 学校级 AI（可选）；注入后分析开关与密钥均按学校隔离。
    school_ai: Option<Arc<crate::school_ai::SchoolAiService>>,
    /// 进程内缓存：按租户、课程、题目内容和作答隔离，避免改题后复用旧分析。
    cache: Mutex<HashMap<u64, (Instant, String)>>,
}

const CACHE_TTL: Duration = Duration::from_secs(600);
const CACHE_CAP: usize = 500;

impl AiService {
    pub fn new(
        config: Arc<dyn AiConfigRepository>,
        analyzer: Arc<dyn AiAnalyzer>,
        deck: Arc<DeckService>,
    ) -> Self {
        Self::with_school_ai(config, analyzer, deck, None)
    }

    pub fn with_school_ai(
        config: Arc<dyn AiConfigRepository>,
        analyzer: Arc<dyn AiAnalyzer>,
        deck: Arc<DeckService>,
        school_ai: Option<Arc<crate::school_ai::SchoolAiService>>,
    ) -> Self {
        Self {
            config,
            analyzer,
            deck,
            school_ai,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// 状态查询只返回关闭状态，不暴露学校关系或数据库异常。
    fn disabled_status() -> AiStatus {
        AiStatus {
            enabled: false,
            model: String::new(),
        }
    }

    fn ensure_admin(admin: &TeacherAccount) -> DomainResult<()> {
        if admin.role != Role::Admin {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    async fn load_or_default(&self) -> DomainResult<AiConfig> {
        Ok(self.config.load().await?.unwrap_or(AiConfig {
            enabled: false,
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            system_prompt: DEFAULT_SYSTEM_PROMPT.to_string(),
            fallback_base_url: String::new(),
            fallback_api_key: String::new(),
            fallback_model: String::new(),
        }))
    }

    /// 学生端：AI 是否可用。
    pub async fn status(&self) -> DomainResult<AiStatus> {
        self.status_for(None).await
    }

    pub async fn status_for(&self, user_id: Option<&str>) -> DomainResult<AiStatus> {
        let cfg = match self.school_ai.as_ref() {
            Some(school) => match user_id {
                Some(uid) => school
                    .config_for(uid)
                    .await
                    .map(|(_, c)| c)
                    .unwrap_or_else(|_| Self::disabled_config()),
                None => Self::disabled_config(),
            },
            None => self.load_or_default().await?,
        };
        if !cfg.ready() {
            return Ok(Self::disabled_status());
        }
        Ok(AiStatus {
            enabled: true,
            model: cfg.active_model().to_string(),
        })
    }

    fn disabled_config() -> AiConfig {
        AiConfig {
            enabled: false,
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            system_prompt: DEFAULT_SYSTEM_PROMPT.to_string(),
            fallback_base_url: String::new(),
            fallback_api_key: String::new(),
            fallback_model: String::new(),
        }
    }

    /// 不保存明文密钥的配置指纹；学校键仍参与隔离。
    /// 备用线路地址/模型变化同样必须使缓存失效。
    fn config_cache_key(school_id: &str, cfg: &AiConfig) -> u64 {
        let mut hash = DefaultHasher::new();
        school_id.hash(&mut hash);
        cfg.enabled.hash(&mut hash);
        cfg.base_url.hash(&mut hash);
        cfg.model.hash(&mut hash);
        cfg.system_prompt.hash(&mut hash);
        cfg.fallback_base_url.hash(&mut hash);
        cfg.fallback_model.hash(&mut hash);
        hash.finish()
    }

    /// 管理员：读取配置（密钥脱敏回显）。
    pub async fn get_config(&self, admin: &TeacherAccount) -> DomainResult<AiConfigView> {
        Self::ensure_admin(admin)?;
        let cfg = self.load_or_default().await?;
        let api_key_masked = cfg.masked_key();
        let has_key = !cfg.api_key.trim().is_empty();
        Ok(AiConfigView {
            enabled: cfg.enabled,
            base_url: cfg.base_url,
            model: cfg.model,
            system_prompt: cfg.system_prompt,
            api_key_masked,
            has_key,
        })
    }

    /// 管理员：保存配置。密钥留空沿用旧值。
    pub async fn save_config(
        &self,
        admin: &TeacherAccount,
        input: AiConfigInput,
    ) -> DomainResult<AiConfigView> {
        Self::ensure_admin(admin)?;
        let cfg = self.merge(input).await?;
        cfg.validate()?;
        self.config.save(&cfg).await?;
        let api_key_masked = cfg.masked_key();
        let has_key = !cfg.api_key.trim().is_empty();
        Ok(AiConfigView {
            enabled: cfg.enabled,
            base_url: cfg.base_url,
            model: cfg.model,
            system_prompt: cfg.system_prompt,
            api_key_masked,
            has_key,
        })
    }

    /// 管理员：用当前（或待保存的）配置做一次连通性测试。
    pub async fn test_config(
        &self,
        admin: &TeacherAccount,
        input: AiConfigInput,
    ) -> DomainResult<()> {
        Self::ensure_admin(admin)?;
        let cfg = self.merge(input).await?;
        cfg.validate()?;
        if cfg.base_url.trim().is_empty() {
            return Err(DomainError::invalid("请先填写接口地址"));
        }
        self.analyzer.test(&cfg).await
    }

    /// 把提交值与已存配置合并（密钥留空沿用），不做校验。
    async fn merge(&self, input: AiConfigInput) -> DomainResult<AiConfig> {
        let old = self.load_or_default().await?;
        let key = match input.api_key {
            Some(k) if !k.trim().is_empty() => k.trim().to_string(),
            _ => old.api_key,
        };
        Ok(AiConfig {
            enabled: input.enabled,
            base_url: input.base_url.trim().to_string(),
            api_key: key,
            model: input.model.trim().to_string(),
            system_prompt: if input.system_prompt.trim().is_empty() {
                DEFAULT_SYSTEM_PROMPT.to_string()
            } else {
                input.system_prompt
            },
            // 平台级配置只维护单线路；备用线路仅学校级配置使用。
            fallback_base_url: String::new(),
            fallback_api_key: String::new(),
            fallback_model: String::new(),
        })
    }

    /// 学生：对某道题获取解题分析，只使用请求中的当前作答。
    pub async fn analyze(
        &self,
        course_id: &str,
        material_id: &str,
        qid: &str,
        answer: Option<&str>,
    ) -> DomainResult<String> {
        self.analyze_for(None, course_id, material_id, qid, answer)
            .await
    }

    pub async fn analyze_for(
        &self,
        user_id: Option<&str>,
        course_id: &str,
        material_id: &str,
        qid: &str,
        answer: Option<&str>,
    ) -> DomainResult<String> {
        let (school_scope, school_key, cfg) = match self.school_ai.as_ref() {
            Some(school) => {
                let uid = user_id.ok_or(DomainError::Forbidden)?;
                let (school_id, cfg) = school.config_for(uid).await?;
                let key = Self::config_cache_key(school_id.as_str(), &cfg);
                (Some(school_id), key, cfg)
            }
            None => {
                let cfg = self.load_or_default().await?;
                // 兼容未注入学校 AI 的旧运行方式；密钥变化也必须使缓存失效。
                let mut secret_hash = DefaultHasher::new();
                cfg.api_key.hash(&mut secret_hash);
                (
                    None,
                    Self::config_cache_key("", &cfg) ^ secret_hash.finish(),
                    cfg,
                )
            }
        };
        if !cfg.ready() {
            return Err(DomainError::conflict("本校管理员尚未开启 AI 解题分析"));
        }
        let brief = self
            .deck
            .question_brief(course_id, material_id, qid)
            .await?;

        let raw = answer.unwrap_or("").trim().to_string();
        let student_readable = readable_student(&brief.kind, &brief.options, &raw);

        // 学校配置可在读取题目期间被保存，缓存命中前再次读取配置。
        let current_key = match self.school_ai.as_ref() {
            Some(school) => {
                let uid = user_id.ok_or(DomainError::Forbidden)?;
                let (school_id, cfg) = school.config_for(uid).await?;
                Self::config_cache_key(school_id.as_str(), &cfg)
            }
            None => {
                let cfg = self.load_or_default().await?;
                if !cfg.ready() {
                    return Err(DomainError::conflict("管理员尚未开启 AI 解题分析"));
                }
                let mut secret_hash = DefaultHasher::new();
                cfg.api_key.hash(&mut secret_hash);
                Self::config_cache_key("", &cfg) ^ secret_hash.finish()
            }
        };

        // 题目内容也参与缓存键：教师修改题干/选项/答案后，旧分析必须失效。
        let mut hash = DefaultHasher::new();
        school_key.hash(&mut hash);
        course_id.hash(&mut hash);
        material_id.hash(&mut hash);
        qid.hash(&mut hash);
        brief.question.hash(&mut hash);
        brief.correct_answer.hash(&mut hash);
        for option in &brief.options {
            option.hash(&mut hash);
        }
        raw.hash(&mut hash);
        let cache_key = hash.finish();
        // 配置在读取题目期间被保存/关闭时，不复用旧配置缓存。
        if current_key != school_key {
            return Err(DomainError::conflict("AI 配置已变更，请重新发起分析"));
        }
        {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, text)) = cache.get(&cache_key) {
                if at.elapsed() < CACHE_TTL {
                    return Ok(text.clone());
                }
            }
        }

        let input = AnalysisInput {
            kind: brief.kind,
            question: brief.question,
            options: brief.options,
            correct_answer: brief.correct_answer,
            student_answer: student_readable,
        };
        // 学校级配置支持双线路：主线路失败且备用线路可用时自动回退，并记录实际命中线路。
        let outcome =
            crate::school_ai::analyze_with_fallback(self.analyzer.as_ref(), &cfg, &input).await;
        if let (Some(school), Some(school_id)) = (self.school_ai.as_ref(), school_scope.as_ref()) {
            let line = match &outcome {
                Ok((_, line)) => *line,
                Err(_) => crate::school_ai::AiLine::Down,
            };
            school.record_line(school_id, line);
        }
        let (text, _) = outcome?;

        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= CACHE_CAP {
            cache.clear();
        }
        cache.insert(cache_key, (Instant::now(), text.clone()));
        Ok(text)
    }
}

/// 管理员回显视图（密钥脱敏）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct AiConfigView {
    pub enabled: bool,
    pub base_url: String,
    pub model: String,
    pub system_prompt: String,
    pub api_key_masked: String,
    pub has_key: bool,
}

/// 学生作答原始值 → 可读文字（与标准答案口径一致）。
fn readable_student(kind: &str, options: &[String], raw: &str) -> String {
    let pick = |i: usize| options.get(i).cloned().unwrap_or_default();
    match kind {
        "single" => raw
            .trim()
            .parse::<usize>()
            .map(pick)
            .unwrap_or_else(|_| raw.trim().to_string()),
        "multi" => raw
            .split([',', '，', ' '])
            .filter_map(|s| s.trim().parse::<usize>().ok())
            .map(pick)
            .collect::<Vec<_>>()
            .join("、"),
        _ => raw.trim().to_string(),
    }
}
