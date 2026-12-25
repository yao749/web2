//! AI 解题分析：配置值对象 + 分析端口。
//! 领域只关心「配置是否可用」「题目与学生答案如何组织成提问」，
//! 具体走哪家 OpenAI 兼容接口由基础设施适配器决定。
use async_trait::async_trait;

use crate::error::{DomainError, DomainResult};

/// 管理员维护的接口配置（全站共用一份）。
/// 学校级配置支持双线路：主线路（如局域网 CC-Router）+ 备用线路（公网 API），
/// 主线路失败且备用线路可用时由应用层自动回退。
#[derive(Debug, Clone)]
pub struct AiConfig {
    pub enabled: bool,
    /// 形如 `https://api.openai.com/v1`，结尾不带 `/`
    pub base_url: String,
    /// 部分本地服务无需密钥，允许为空
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
    /// 备用线路（公网 API）：主线路失败时回退；空串表示未配置备用线路。
    pub fallback_base_url: String,
    pub fallback_api_key: String,
    pub fallback_model: String,
}

impl AiConfig {
    pub const MAX_URL: usize = 300;
    pub const MAX_KEY: usize = 300;
    pub const MAX_MODEL: usize = 120;
    pub const MAX_PROMPT: usize = 2000;

    fn line_ready(url: &str, model: &str) -> bool {
        !url.trim().is_empty() && !model.trim().is_empty()
    }

    fn validate_line(url: &str, key: &str, model: &str, label: &str) -> DomainResult<()> {
        let url = url.trim();
        if url.len() > Self::MAX_URL {
            return Err(DomainError::invalid(format!("{label}接口地址过长")));
        }
        if !url.is_empty() && !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(DomainError::invalid(format!(
                "{label}接口地址需以 http:// 或 https:// 开头"
            )));
        }
        crate::net_guard::validate_external_ai_url(url)?;
        if key.len() > Self::MAX_KEY {
            return Err(DomainError::invalid(format!("{label} API Key 过长")));
        }
        if model.trim().chars().count() > Self::MAX_MODEL {
            return Err(DomainError::invalid(format!(
                "{label}模型名称不超过 120 字"
            )));
        }
        match (url.is_empty(), model.trim().is_empty()) {
            (false, true) => Err(DomainError::invalid(format!("请填写{label}模型名称"))),
            (true, false) => Err(DomainError::invalid(format!(
                "填写{label}模型时请同时填写{label}接口地址"
            ))),
            _ => Ok(()),
        }
    }

    /// 保存前校验：已填写的接口地址必须是允许的 http(s)（公网强制 https），模型与提示词不超长。
    /// 线路可只配一条：地址与模型必须成对出现（都为空或都填写）。
    pub fn validate(&self) -> DomainResult<()> {
        Self::validate_line(&self.base_url, &self.api_key, &self.model, "主线路")?;
        Self::validate_line(
            &self.fallback_base_url,
            &self.fallback_api_key,
            &self.fallback_model,
            "备用线路",
        )?;
        if self.system_prompt.chars().count() > Self::MAX_PROMPT {
            return Err(DomainError::invalid("系统提示词不超过 2000 字"));
        }
        Ok(())
    }

    /// 主线路（地址 + 模型）是否齐全。
    pub fn primary_ready(&self) -> bool {
        Self::line_ready(&self.base_url, &self.model)
    }

    /// 备用线路（地址 + 模型）是否齐全。
    pub fn fallback_ready(&self) -> bool {
        Self::line_ready(&self.fallback_base_url, &self.fallback_model)
    }

    /// 真正可对外提供分析：启用 + 至少一条线路齐全。
    pub fn ready(&self) -> bool {
        self.enabled && (self.primary_ready() || self.fallback_ready())
    }

    /// 对外展示的模型名：优先主线路，只配了备用线路时显示备用模型。
    pub fn active_model(&self) -> &str {
        if self.primary_ready() {
            self.model.trim()
        } else {
            self.fallback_model.trim()
        }
    }

    /// 把备用线路转成可直接交给分析适配器的配置（不带备用字段，避免递归回退）。
    pub fn fallback_config(&self) -> AiConfig {
        AiConfig {
            enabled: true,
            base_url: self.fallback_base_url.trim().to_string(),
            api_key: self.fallback_api_key.trim().to_string(),
            model: self.fallback_model.trim().to_string(),
            system_prompt: self.system_prompt.clone(),
            fallback_base_url: String::new(),
            fallback_api_key: String::new(),
            fallback_model: String::new(),
        }
    }

    /// 给管理员回显用的脱敏密钥：`sk-abcd…wxyz`
    pub fn masked_key(&self) -> String {
        mask_ai_secret(&self.api_key)
    }

    pub fn masked_fallback_key(&self) -> String {
        mask_ai_secret(&self.fallback_api_key)
    }
}

fn mask_ai_secret(raw: &str) -> String {
    let k = raw.trim();
    if k.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = k.chars().collect();
    if chars.len() <= 8 {
        return "••••".to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

/// 学校级 AI 配置仓储：学校键必须来自服务端成员关系，不能由客户端任意指定。
#[async_trait]
pub trait SchoolAiConfigRepository: Send + Sync {
    async fn load(
        &self,
        school_id: &crate::school_membership::SchoolId,
    ) -> DomainResult<Option<AiConfig>>;
    async fn save(
        &self,
        school_id: &crate::school_membership::SchoolId,
        cfg: &AiConfig,
    ) -> DomainResult<()>;
}

/// 默认系统提示词：面向中小学课堂的解题分析语气。
pub const DEFAULT_SYSTEM_PROMPT: &str =
    "你是一位耐心、善于启发的老师。学生做完课堂练习后，请你针对这道题给出解题分析：\
先点明考查的知识点，再讲清正确的解题思路与步骤，如果学生答错了，温和地指出错在哪里、为什么错，\
最后给一句可迁移的小结。语言简体中文、条理清楚、控制在 300 字以内，不要输出与题目无关的内容。";

/// 一道题的分析输入（已脱敏：只含题目本身与该生的作答，不含他人数据）。
#[derive(Debug, Clone)]
pub struct AnalysisInput {
    /// single / multi / fill
    pub kind: String,
    pub question: String,
    pub options: Vec<String>,
    /// 人类可读的标准答案（选项已转成文字）
    pub correct_answer: String,
    /// 人类可读的学生答案，可能为空（未作答）
    pub student_answer: String,
}

impl AnalysisInput {
    /// 组织成发给模型的用户消息。
    pub fn prompt(&self) -> String {
        let kind_name = match self.kind.as_str() {
            "single" => "单选题",
            "multi" => "多选题",
            "qa" => "问答题",
            _ => "填空题",
        };
        let mut s = format!("【题型】{kind_name}\n【题目】{}\n", self.question.trim());
        if !self.options.is_empty() {
            s.push_str("【选项】\n");
            for (i, o) in self.options.iter().enumerate() {
                let letter = (b'A' + i as u8) as char;
                s.push_str(&format!("{letter}. {o}\n"));
            }
        }
        s.push_str(&format!("【标准答案】{}\n", self.correct_answer));
        if self.student_answer.trim().is_empty() {
            s.push_str("【学生作答】（尚未作答）\n");
        } else {
            s.push_str(&format!("【学生作答】{}\n", self.student_answer));
        }
        s.push_str("请给出这道题的解题分析。");
        s
    }
}

/// AI 分析端口：基础设施用 reqwest 调 OpenAI 兼容接口实现。
#[async_trait]
pub trait AiAnalyzer: Send + Sync {
    /// 返回模型生成的解题分析文本。
    async fn analyze(&self, cfg: &AiConfig, input: &AnalysisInput) -> DomainResult<String>;
    /// 连通性测试：发一条极短请求，验证地址 / 密钥 / 模型可用。
    async fn test(&self, cfg: &AiConfig) -> DomainResult<()>;
    /// 试卷图片识别：把整张试卷图片交给多模态模型，返回题目 JSON 文本。
    async fn vision_questions(
        &self,
        cfg: &AiConfig,
        image: &[u8],
        mime: &str,
    ) -> DomainResult<String>;
}

/// 试卷图片识别提示词：要求模型只输出题目 JSON，便于程序直接解析。
pub const EXAM_VISION_PROMPT: &str = "你是试卷录入员。请识别图片中的全部题目，只输出一个 JSON 数组，不要任何解释或 markdown 代码块。\
每个元素形如 {\"type\":\"single|multi|fill|qa\",\"q\":\"题干\",\"options\":[\"选项文字\"],\"answer\":答案,\"keywords\":[\"评分关键词\"]}。\
规则：single 的 answer 为正确选项下标(从0开始的整数)；multi 的 answer 为下标数组；fill 的 answer 为字符串(多个可接受写法用|分隔)；\
qa 的 answer 为参考答案字符串、keywords 为评分关键词数组(可空)。选择题 options 不含 A. B. 字母前缀。无法识别的空题跳过。";

/// 教师个人 AI 的默认系统提示词：面向课件制作，而不是学生解题。
pub const DEFAULT_TEACHER_SYSTEM_PROMPT: &str =
    "你是一位熟悉中小学课堂的中文教学设计助手。你的任务是帮助教师把一节 45 分钟的课做成\
     可直接投屏、可学生作答的课堂课件。内容要具体、分层、少空话，优先使用教师给的材料；\
     不要编造教材页码、学校名称、考试成绩等无法核对的事实。输出必须遵守用户要求的 JSON 结构。";

/// 教师个人 AI 的服务来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiProvider {
    /// 只调用外部 OpenAI 兼容接口。
    External,
    /// 只调用教师电脑上的 Agent Bridge。
    Agent,
    /// 优先本地 Agent，失败时回退外部接口。
    Hybrid,
}

impl AiProvider {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::External => "external",
            Self::Agent => "agent",
            Self::Hybrid => "hybrid",
        }
    }

    pub fn parse(raw: &str) -> DomainResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "external" | "openai" => Ok(Self::External),
            "agent" | "local" | "local-agent" => Ok(Self::Agent),
            "hybrid" | "both" => Ok(Self::Hybrid),
            other => Err(DomainError::invalid(format!("未知 AI 来源 {other}"))),
        }
    }
}

/// 教师个人 AI / 本地 Agent 配置（一位教师一行）。
#[derive(Debug, Clone)]
pub struct TeacherAiConfig {
    pub enabled: bool,
    pub provider: AiProvider,
    /// 外部 OpenAI 兼容接口，形如 `http://127.0.0.1:11434/v1`
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
    /// 本地 Agent Bridge 地址，只允许回环地址，避免把学校服务器变成 SSRF 跳板。
    pub agent_url: String,
    pub agent_token: String,
    pub agent_name: String,
}

impl TeacherAiConfig {
    pub const MAX_URL: usize = 300;
    pub const MAX_KEY: usize = 300;
    pub const MAX_MODEL: usize = 120;
    pub const MAX_PROMPT: usize = 2000;
    pub const MAX_AGENT_NAME: usize = 120;

    pub fn default_with_teacher(teacher: &crate::user::TeacherAccount) -> Self {
        Self {
            enabled: false,
            provider: AiProvider::External,
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            system_prompt: DEFAULT_TEACHER_SYSTEM_PROMPT.to_string(),
            agent_url: String::new(),
            agent_token: String::new(),
            agent_name: format!("{} 的本地 Agent", teacher.real_name),
        }
    }

    pub fn validate(&self) -> DomainResult<()> {
        if self.base_url.len() > Self::MAX_URL {
            return Err(DomainError::invalid("外部接口地址过长"));
        }
        if !self.base_url.trim().is_empty()
            && !self.base_url.trim().starts_with("http://")
            && !self.base_url.trim().starts_with("https://")
        {
            return Err(DomainError::invalid(
                "外部接口地址需以 http:// 或 https:// 开头",
            ));
        }
        crate::net_guard::validate_external_ai_url(&self.base_url)?;
        if self.api_key.len() > Self::MAX_KEY {
            return Err(DomainError::invalid("API Key 过长"));
        }
        if self.model.chars().count() > Self::MAX_MODEL {
            return Err(DomainError::invalid("模型名称不超过 120 字"));
        }
        if self.system_prompt.chars().count() > Self::MAX_PROMPT {
            return Err(DomainError::invalid("系统提示词不超过 2000 字"));
        }
        if self.agent_url.len() > Self::MAX_URL {
            return Err(DomainError::invalid("Agent 地址过长"));
        }
        crate::net_guard::validate_agent_url(&self.agent_url)?;
        if self.agent_name.chars().count() > Self::MAX_AGENT_NAME {
            return Err(DomainError::invalid("Agent 名称不超过 120 字"));
        }
        if !self.agent_url.trim().is_empty() && !is_loopback_agent_url(&self.agent_url) {
            return Err(DomainError::invalid(
                "本地 Agent 必须使用 127.0.0.1 / localhost / [::1] 回环地址",
            ));
        }
        if self.agent_token.len() > Self::MAX_KEY {
            return Err(DomainError::invalid("Agent 访问令牌过长"));
        }
        if self.enabled {
            match self.provider {
                AiProvider::External => {
                    if self.base_url.trim().is_empty() || self.model.trim().is_empty() {
                        return Err(DomainError::invalid(
                            "启用外部 AI 时请填写接口地址与模型名称",
                        ));
                    }
                }
                AiProvider::Agent => {
                    if self.agent_url.trim().is_empty() {
                        return Err(DomainError::invalid("启用本地 Agent 时请填写 Agent 地址"));
                    }
                    if self.agent_token.trim().is_empty() {
                        return Err(DomainError::invalid("启用本地 Agent 时请填写访问令牌"));
                    }
                }
                AiProvider::Hybrid => {
                    if self.agent_url.trim().is_empty() || self.agent_token.trim().is_empty() {
                        return Err(DomainError::invalid(
                            "混合模式需要本地 Agent 地址与访问令牌",
                        ));
                    }
                    if self.base_url.trim().is_empty() || self.model.trim().is_empty() {
                        return Err(DomainError::invalid("混合模式还需要外部接口地址与模型名称"));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn external_ready(&self) -> bool {
        self.enabled && !self.base_url.trim().is_empty() && !self.model.trim().is_empty()
    }

    pub fn agent_ready(&self) -> bool {
        self.enabled && !self.agent_url.trim().is_empty() && !self.agent_token.trim().is_empty()
    }

    pub fn ready(&self) -> bool {
        match self.provider {
            AiProvider::External => self.external_ready(),
            AiProvider::Agent => self.agent_ready(),
            AiProvider::Hybrid => self.agent_ready() || self.external_ready(),
        }
    }

    pub fn external_config(&self) -> AiConfig {
        AiConfig {
            enabled: self.enabled,
            base_url: self.base_url.trim().to_string(),
            api_key: self.api_key.clone(),
            model: self.model.trim().to_string(),
            system_prompt: self.system_prompt.clone(),
            fallback_base_url: String::new(),
            fallback_api_key: String::new(),
            fallback_model: String::new(),
        }
    }

    pub fn masked_api_key(&self) -> String {
        mask_secret(&self.api_key)
    }

    pub fn masked_agent_token(&self) -> String {
        mask_secret(&self.agent_token)
    }
}

fn mask_secret(raw: &str) -> String {
    let k = raw.trim();
    if k.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = k.chars().collect();
    if chars.len() <= 8 {
        return "••••".to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

fn is_loopback_agent_url(raw: &str) -> bool {
    let s = raw.trim().to_ascii_lowercase();
    s.starts_with("http://127.0.0.1:")
        || s == "http://127.0.0.1"
        || s.starts_with("http://localhost:")
        || s == "http://localhost"
        || s.starts_with("http://[::1]:")
        || s == "http://[::1]"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn teacher_cfg(base_url: &str, agent_url: &str) -> TeacherAiConfig {
        TeacherAiConfig {
            enabled: false,
            provider: AiProvider::External,
            base_url: base_url.to_string(),
            api_key: String::new(),
            model: "test".to_string(),
            system_prompt: String::new(),
            agent_url: agent_url.to_string(),
            agent_token: String::new(),
            agent_name: "agent".to_string(),
        }
    }

    fn school_cfg() -> AiConfig {
        AiConfig {
            enabled: true,
            base_url: "http://127.0.0.1:23456/v1".to_string(),
            api_key: String::new(),
            model: "local-model".to_string(),
            system_prompt: String::new(),
            fallback_base_url: "https://api.deepseek.com/v1".to_string(),
            fallback_api_key: "sk-fallback-12345678".to_string(),
            fallback_model: "deepseek-chat".to_string(),
        }
    }

    #[test]
    fn school_dual_line_config_validates_and_falls_back() {
        let cfg = school_cfg();
        assert!(cfg.validate().is_ok());
        assert!(cfg.primary_ready() && cfg.fallback_ready() && cfg.ready());
        assert_eq!(cfg.active_model(), "local-model");
        let fb = cfg.fallback_config();
        assert_eq!(fb.base_url, "https://api.deepseek.com/v1");
        assert_eq!(fb.model, "deepseek-chat");
        assert!(fb.primary_ready());
        assert!(!fb.fallback_ready(), "备用配置不得再次携带备用线路");
        assert_eq!(cfg.masked_fallback_key(), "sk-f…5678");
    }

    #[test]
    fn school_dual_line_allows_single_line_and_rejects_partial() {
        // 只配主线路（本机 CC-Router）
        let mut cfg = school_cfg();
        cfg.fallback_base_url.clear();
        cfg.fallback_api_key.clear();
        cfg.fallback_model.clear();
        assert!(cfg.validate().is_ok());
        assert!(cfg.ready() && !cfg.fallback_ready());

        // 只配备用线路（公网 API）
        let mut cfg = school_cfg();
        cfg.base_url.clear();
        cfg.model.clear();
        assert!(cfg.validate().is_ok());
        assert!(cfg.ready() && !cfg.primary_ready());
        assert_eq!(cfg.active_model(), "deepseek-chat");

        // 地址与模型必须成对
        let mut cfg = school_cfg();
        cfg.fallback_model.clear();
        assert!(cfg.validate().is_err());
        let mut cfg = school_cfg();
        cfg.model.clear();
        assert!(cfg.validate().is_err());
        let mut cfg = school_cfg();
        cfg.base_url.clear();
        assert!(cfg.validate().is_err(), "只填主线路模型不填地址也应拒绝");

        // 备用线路同样受 net_guard 约束：公网必须 https，禁止内网地址
        let mut cfg = school_cfg();
        cfg.fallback_base_url = "http://api.deepseek.com/v1".to_string();
        assert!(cfg.validate().is_err());
        let mut cfg = school_cfg();
        cfg.fallback_base_url = "http://10.0.0.8/v1".to_string();
        assert!(cfg.validate().is_err());

        // 启用但两条线路都不完整 → 不可用
        let cfg = AiConfig {
            enabled: true,
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            system_prompt: String::new(),
            fallback_base_url: String::new(),
            fallback_api_key: String::new(),
            fallback_model: String::new(),
        };
        assert!(!cfg.ready());
    }

    #[test]
    fn teacher_config_blocks_ssrf_targets() {
        assert!(teacher_cfg("http://127.0.0.1:3306", "").validate().is_err());
        assert!(teacher_cfg("http://10.0.0.8/v1", "").validate().is_err());
        assert!(teacher_cfg("https://api.example.com/v1", "")
            .validate()
            .is_ok());
        assert!(teacher_cfg("http://127.0.0.1:11434/v1", "")
            .validate()
            .is_ok());
        assert!(teacher_cfg("http://127.0.0.1:23456/v1", "")
            .validate()
            .is_ok());
        assert!(teacher_cfg("http://127.0.0.1:23457/v1", "")
            .validate()
            .is_err());
    }

    #[test]
    fn teacher_agent_only_allows_loopback() {
        assert!(teacher_cfg("", "http://127.0.0.1:8765").validate().is_ok());
        assert!(teacher_cfg("", "https://evil.example").validate().is_err());
    }
}

/// Agent Bridge 暴露的一项技能。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AgentSkill {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub requires_agent: bool,
}

/// Agent Bridge 的 manifest 响应。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AgentManifest {
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub skills: Vec<AgentSkill>,
}

/// 一次本地 Agent 技能执行结果。
#[derive(Debug, Clone)]
pub struct AgentRunResult {
    pub text: String,
    /// Agent 返回的结构化课件补丁，JSON 字符串；可选。
    pub patch_json: Option<String>,
}

/// 本地 Agent 客户端端口。
#[async_trait]
pub trait LocalAgentClient: Send + Sync {
    /// 发现 Agent 与技能列表。
    async fn manifest(&self, cfg: &TeacherAiConfig) -> DomainResult<AgentManifest>;
    /// 执行一个技能。
    async fn run(
        &self,
        cfg: &TeacherAiConfig,
        skill: &str,
        input_json: &str,
    ) -> DomainResult<AgentRunResult>;
}

/// 给外部 OpenAI 兼容接口补一个通用“文本补全”方法，供课件助手复用。
#[async_trait]
pub trait AiTextCompleter: Send + Sync {
    async fn complete(
        &self,
        cfg: &AiConfig,
        system_prompt: &str,
        user_prompt: &str,
        max_tokens: u32,
    ) -> DomainResult<String>;

    /// 多轮对话补全。消息角色仅限 system/user/assistant，具体协议由适配器组织。
    async fn complete_messages(
        &self,
        cfg: &AiConfig,
        system_prompt: &str,
        messages: &[(String, String)],
        max_tokens: u32,
    ) -> DomainResult<String>;
}
