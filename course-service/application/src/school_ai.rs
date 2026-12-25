//! 学校级 AI：仅小管理员维护配置；师生按服务端解析的学校使用同一开关。
//! 支持双线路：主线路（如局域网 CC-Router）失败时自动回退到备用线路（公网 API）。
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use domain::ai::{
    AiAnalyzer, AiConfig, AiTextCompleter, AnalysisInput, SchoolAiConfigRepository,
    DEFAULT_SYSTEM_PROMPT,
};
use domain::error::{DomainError, DomainResult};
use domain::school_membership::{SchoolId, SchoolRole};
use domain::school_membership_port::SchoolMembershipRepository;
use domain::user::TeacherAccount;
use serde::Deserialize;
use serde_json::Value;

use crate::deck::{block_is_gradeable, grade_block, DeckBlock, DeckService};
use crate::exam::{ExamAiContext, ExamClassAiContext, ExamSubjectiveAiContext};
use domain::programming::ProgrammingSample;
use domain::wrong_question::WrongQuestion;
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchoolAiConfigInput {
    pub enabled: bool,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub system_prompt: String,
    /// 备用线路（公网 API）；整条留空表示不配置备用线路。
    #[serde(default)]
    pub fallback_base_url: String,
    #[serde(default)]
    pub fallback_api_key: Option<String>,
    #[serde(default)]
    pub fallback_model: String,
}

impl SchoolAiConfigInput {
    fn into_config(self, old: AiConfig) -> AiConfig {
        // 页面留空密钥表示沿用已存值，不能把已配置的密钥意外清空。
        fn retain_key(new: Option<String>, old: String) -> String {
            match new {
                Some(key) if !key.trim().is_empty() => key.trim().to_string(),
                _ => old,
            }
        }
        AiConfig {
            enabled: self.enabled,
            base_url: self.base_url.trim().to_string(),
            api_key: retain_key(self.api_key, old.api_key),
            model: self.model.trim().to_string(),
            system_prompt: if self.system_prompt.trim().is_empty() {
                DEFAULT_SYSTEM_PROMPT.to_string()
            } else {
                self.system_prompt
            },
            fallback_base_url: self.fallback_base_url.trim().to_string(),
            fallback_api_key: retain_key(self.fallback_api_key, old.fallback_api_key),
            fallback_model: self.fallback_model.trim().to_string(),
        }
    }
}

#[derive(Debug)]
struct LineTestOutcome {
    ok: Option<bool>,
    error: Option<DomainError>,
}

impl LineTestOutcome {
    fn not_configured() -> Self {
        Self {
            ok: None,
            error: None,
        }
    }

    fn from_result(result: DomainResult<String>) -> Self {
        match result {
            Ok(_) => Self {
                ok: Some(true),
                error: None,
            },
            Err(error) => Self {
                ok: Some(false),
                error: Some(error),
            },
        }
    }

    fn failed_error(&self, label: &str) -> DomainError {
        self.error.as_ref().map_or_else(
            || DomainError::internal(format!("{label}连接失败")),
            |error| match error {
                DomainError::Internal(message) => DomainError::internal(message.clone()),
                other => DomainError::internal(other.to_string()),
            },
        )
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SchoolAiConfigView {
    pub school_id: String,
    pub enabled: bool,
    pub base_url: String,
    pub model: String,
    pub system_prompt: String,
    pub api_key_masked: String,
    pub has_key: bool,
    pub fallback_base_url: String,
    pub fallback_model: String,
    pub fallback_api_key_masked: String,
    pub has_fallback_key: bool,
    /// 备用线路是否已配置齐全（地址 + 模型）。
    pub fallback_configured: bool,
    /// 最近一次实际调用走的线路：primary / fallback / down；空串表示尚无调用。
    pub last_line: String,
}

/// 一次 AI 调用实际命中的线路。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiLine {
    Primary,
    Fallback,
    Down,
}

impl AiLine {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Fallback => "fallback",
            Self::Down => "down",
        }
    }
}

/// 连通性测试结果：分别报告主线与备用线路，前端据此提示。
#[derive(Debug, Clone, serde::Serialize)]
pub struct SchoolAiTestResult {
    pub ok: bool,
    pub primary_ok: Option<bool>,
    pub fallback_ok: Option<bool>,
    /// 实际可用的线路：primary / fallback。
    pub used: String,
    pub message: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SchoolAiStatus {
    pub enabled: bool,
    pub model: String,
    pub school_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerateExamInput {
    pub material_id: String,
    pub topic: String,
    #[serde(default)]
    pub count: Option<u32>,
    #[serde(default)]
    pub kinds: Option<Vec<String>>,
}

pub struct SchoolAiService {
    configs: Arc<dyn SchoolAiConfigRepository>,
    memberships: Arc<dyn SchoolMembershipRepository>,
    analyzer: Arc<dyn AiTextCompleter>,
    deck: Arc<DeckService>,
    /// 每所学校最近一次实际调用命中的线路（仅进程内状态，用于管理页提示）。
    last_lines: Mutex<HashMap<String, AiLine>>,
}

impl SchoolAiService {
    pub fn new(
        configs: Arc<dyn SchoolAiConfigRepository>,
        memberships: Arc<dyn SchoolMembershipRepository>,
        analyzer: Arc<dyn AiTextCompleter>,
        deck: Arc<DeckService>,
    ) -> Self {
        Self {
            configs,
            memberships,
            analyzer,
            deck,
            last_lines: Mutex::new(HashMap::new()),
        }
    }

    pub fn record_line(&self, school_id: &SchoolId, line: AiLine) {
        let mut lines = self.last_lines.lock().unwrap_or_else(|e| e.into_inner());
        lines.insert(school_id.as_str().to_string(), line);
    }

    pub fn last_line(&self, school_id: &SchoolId) -> Option<AiLine> {
        let lines = self.last_lines.lock().unwrap_or_else(|e| e.into_inner());
        lines.get(school_id.as_str()).copied()
    }

    fn default_config() -> AiConfig {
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

    async fn require_admin(
        &self,
        actor: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<SchoolId> {
        let school_id = SchoolId::new(school_id)?;
        let member = self
            .memberships
            .find(&school_id, actor.id.as_str())
            .await?
            .ok_or(DomainError::Forbidden)?;
        if !member.is_active() || !member.has_active_role(SchoolRole::SchoolAdmin) {
            return Err(DomainError::Forbidden);
        }
        Ok(school_id)
    }

    async fn load(&self, school_id: &SchoolId) -> DomainResult<AiConfig> {
        Ok(self
            .configs
            .load(school_id)
            .await?
            .unwrap_or_else(Self::default_config))
    }

    fn view(&self, school_id: &SchoolId, cfg: &AiConfig) -> SchoolAiConfigView {
        SchoolAiConfigView {
            school_id: school_id.as_str().to_string(),
            enabled: cfg.enabled,
            base_url: cfg.base_url.clone(),
            model: cfg.model.clone(),
            system_prompt: cfg.system_prompt.clone(),
            api_key_masked: cfg.masked_key(),
            has_key: !cfg.api_key.trim().is_empty(),
            fallback_base_url: cfg.fallback_base_url.clone(),
            fallback_model: cfg.fallback_model.clone(),
            fallback_api_key_masked: cfg.masked_fallback_key(),
            has_fallback_key: !cfg.fallback_api_key.trim().is_empty(),
            fallback_configured: cfg.fallback_ready(),
            last_line: self
                .last_line(school_id)
                .map(|l| l.as_str().to_string())
                .unwrap_or_default(),
        }
    }

    pub async fn get_config(
        &self,
        actor: &TeacherAccount,
        school_id: &str,
    ) -> DomainResult<SchoolAiConfigView> {
        let school_id = self.require_admin(actor, school_id).await?;
        Ok(self.view(&school_id, &self.load(&school_id).await?))
    }

    async fn merge(
        &self,
        school_id: &SchoolId,
        input: SchoolAiConfigInput,
    ) -> DomainResult<AiConfig> {
        let old = self.load(school_id).await?;
        let cfg = input.into_config(old);
        cfg.validate()?;
        if cfg.enabled && !cfg.ready() {
            return Err(DomainError::invalid(
                "启用 AI 前请至少填写一条完整线路（接口地址和模型名称）",
            ));
        }
        Ok(cfg)
    }

    pub async fn save_config(
        &self,
        actor: &TeacherAccount,
        school_id: &str,
        input: SchoolAiConfigInput,
    ) -> DomainResult<SchoolAiConfigView> {
        let school_id = self.require_admin(actor, school_id).await?;
        let cfg = self.merge(&school_id, input).await?;
        self.configs.save(&school_id, &cfg).await?;
        Ok(self.view(&school_id, &cfg))
    }

    async fn probe_line(&self, target: AiConfig) -> LineTestOutcome {
        LineTestOutcome::from_result(
            self.analyzer
                .complete(&target, "你是连通性测试助手。", "请只回复 OK", 16)
                .await,
        )
    }

    /// 保存前测试：主线路与备用线路都可用时分别上报；主线失败但备用成功仍算可用，
    /// 提示中写明已回退到备用线路；两条线路都失败才返回错误。
    pub async fn test_config(
        &self,
        actor: &TeacherAccount,
        school_id: &str,
        input: SchoolAiConfigInput,
    ) -> DomainResult<SchoolAiTestResult> {
        let school_id = self.require_admin(actor, school_id).await?;
        let cfg = self.merge(&school_id, input).await?;
        if !cfg.ready() {
            return Err(DomainError::invalid(
                "请先启用 AI 并至少填写一条完整线路（接口地址和模型名称）",
            ));
        }
        let primary = if cfg.primary_ready() {
            self.probe_line(cfg.clone()).await
        } else {
            LineTestOutcome::not_configured()
        };
        let fallback = if cfg.fallback_ready() {
            self.probe_line(cfg.fallback_config()).await
        } else {
            LineTestOutcome::not_configured()
        };
        match (primary.ok, fallback.ok) {
            (Some(true), Some(true)) => Ok(SchoolAiTestResult {
                ok: true,
                primary_ok: primary.ok,
                fallback_ok: fallback.ok,
                used: "primary".to_string(),
                message: "主线路与备用线路均连接成功".to_string(),
            }),
            (Some(true), _) => Ok(SchoolAiTestResult {
                ok: true,
                primary_ok: primary.ok,
                fallback_ok: fallback.ok,
                used: "primary".to_string(),
                message: if fallback.ok == Some(false) {
                    "主线路连接成功；备用线路连接失败，主线路不可用时会无法回退".to_string()
                } else {
                    "主线路连接成功".to_string()
                },
            }),
            (Some(false), Some(true)) => Ok(SchoolAiTestResult {
                ok: true,
                primary_ok: primary.ok,
                fallback_ok: fallback.ok,
                used: "fallback".to_string(),
                message: "主线路连接失败，备用线路连接成功；主线路不可用时会自动回退备用"
                    .to_string(),
            }),
            (None, Some(true)) => Ok(SchoolAiTestResult {
                ok: true,
                primary_ok: primary.ok,
                fallback_ok: fallback.ok,
                used: "fallback".to_string(),
                message: "备用线路连接成功（未配置主线路）".to_string(),
            }),
            (Some(false), Some(false)) => Err(combined_line_error(
                &primary.failed_error("主线路"),
                &fallback.failed_error("备用线路"),
            )),
            (Some(false), None) => Err(primary.failed_error("主线路")),
            (None, Some(false)) => Err(fallback.failed_error("备用线路")),
            (None, None) => Err(DomainError::invalid(
                "请至少填写一条完整线路（接口地址和模型名称）",
            )),
        }
    }

    /// 师生共用：学校来自有效成员关系；未入校/多校账号明确拒绝，绝不回退全局密钥。
    pub async fn resolve_school(&self, user_id: &str) -> DomainResult<SchoolId> {
        let members = self.memberships.list_active_for_user(user_id).await?;
        match members.as_slice() {
            [member] => Ok(member.school_id().clone()),
            [] => Err(DomainError::conflict("账号尚未加入学校，请联系管理员")),
            _ => Err(DomainError::conflict(
                "账号属于多个学校，请联系管理员明确当前学校",
            )),
        }
    }

    pub async fn status_for(&self, user_id: &str) -> DomainResult<SchoolAiStatus> {
        let school_id = self.resolve_school(user_id).await?;
        let cfg = self.load(&school_id).await?;
        Ok(SchoolAiStatus {
            enabled: cfg.ready(),
            model: if cfg.ready() {
                cfg.active_model().to_string()
            } else {
                String::new()
            },
            school_id: school_id.as_str().to_string(),
        })
    }

    pub async fn config_for(&self, user_id: &str) -> DomainResult<(SchoolId, AiConfig)> {
        let school_id = self.resolve_school(user_id).await?;
        let cfg = self.load(&school_id).await?;
        if !cfg.ready() {
            return Err(DomainError::conflict("本校管理员尚未开启 AI 分析"));
        }
        Ok((school_id, cfg))
    }

    /// 校验请求并读取课件素材，避免无效参数触发外部 AI 计费调用。
    async fn exam_source(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        input: &GenerateExamInput,
    ) -> DomainResult<(
        SchoolId,
        AiConfig,
        Vec<DeckBlock>,
        String,
        usize,
        Vec<String>,
    )> {
        let (school_id, cfg) = self.config_for(teacher.id.as_str()).await?;
        if input.material_id.trim().is_empty() {
            return Err(DomainError::invalid("请选择用于出题的课件"));
        }
        let topic = input.topic.trim();
        if topic.is_empty() || topic.chars().count() > 1000 {
            return Err(DomainError::invalid("出题要求请填写 1–1000 字"));
        }
        let count = input.count.unwrap_or(5).clamp(1, 20) as usize;
        let allowed = ["single", "multi", "fill", "qa"];
        let mut kinds = input
            .kinds
            .clone()
            .unwrap_or_else(|| allowed.iter().map(|s| s.to_string()).collect());
        if kinds.is_empty() || kinds.iter().any(|k| !allowed.contains(&k.as_str())) {
            return Err(DomainError::invalid("题型仅支持 single、multi、fill、qa"));
        }
        kinds.sort();
        kinds.dedup();
        let source = self
            .deck
            .question_material_for_teacher(teacher, course_id, &input.material_id)
            .await?;
        if source.is_empty() {
            return Err(DomainError::invalid("所选课件没有可用于出题的题目"));
        }
        Ok((school_id, cfg, source, topic.to_string(), count, kinds))
    }

    /// 学生编程练习 AI 分析：沿用本校小管理员配置（主/备线路、模型与密钥），
    /// 只把题目、公开样例与学生当前代码发给模型，不包含任何隐藏测试点。
    pub async fn analyze_programming(
        &self,
        user_id: &str,
        title: &str,
        description: Option<&str>,
        language_key: &str,
        source_code: &str,
        samples: &[ProgrammingSample],
    ) -> DomainResult<String> {
        let lang = match language_key.trim().to_ascii_lowercase().as_str() {
            "cpp" => "C++",
            "c" => "C",
            "java" => "Java",
            "python" => "Python",
            _ => return Err(DomainError::invalid("编程语言仅支持 C++、C、Java、Python")),
        };
        if source_code.contains('\0') {
            return Err(DomainError::invalid("代码不能包含非法字符"));
        }
        let prompt = build_programming_analysis_prompt(
            title,
            description.unwrap_or(""),
            lang,
            source_code.trim(),
            samples,
        );
        if prompt.chars().count() > MAX_PROGRAMMING_PROMPT_CHARS {
            return Err(DomainError::invalid(
                "题目或代码内容过长，请精简代码后再进行 AI 分析",
            ));
        }
        self.complete_analysis(
            user_id,
            "本次是编程练习分析：请先概括考查知识点与解题思路，再结合学生所选语言和当前代码指出可能的问题、边界情况与时间/空间复杂度；如果代码为空，只给思路和步骤。不要直接贴出完整可提交代码，不要编造隐藏测试点或提及系统配置，用简体中文分点回答，控制在 500 字以内。",
            &prompt,
            1200,
        )
        .await
    }

    /// 错题本 AI 讲解：只把学生本人的这道错题发给本校配置的 AI。
    pub async fn analyze_wrong_question(
        &self,
        user_id: &str,
        question: &WrongQuestion,
    ) -> DomainResult<String> {
        let prompt = build_wrong_question_analysis_prompt(question);
        if prompt.chars().count() > MAX_ANALYSIS_PROMPT_CHARS {
            return Err(DomainError::invalid(
                "这道错题内容过长，暂时无法进行 AI 讲解",
            ));
        }
        self.complete_analysis(
            user_id,
            "本次是错题讲解：请先指出学生答案错在哪里（如果未作答则直接讲思路），再用通俗步骤讲解正确思路，点出关键知识点和易错点，最后给一道同类型巩固小练习（只给题目，不附答案）。不要编造题目中没有的条件，用简体中文分点回答，控制在 500 字以内。",
            &prompt,
            1200,
        )
        .await
    }

    /// 考试交卷后的 AI 分析：只发送当前学生本人的成绩、作答与错题，不含其他学生数据。
    pub async fn analyze_exam(
        &self,
        user_id: &str,
        context: &ExamAiContext,
    ) -> DomainResult<String> {
        let prompt = build_exam_analysis_prompt(context);
        if prompt.chars().count() > MAX_ANALYSIS_PROMPT_CHARS {
            return Err(DomainError::invalid("试卷内容过长，暂时无法生成 AI 分析"));
        }
        self.complete_analysis(
            user_id,
            "本次是考试分析：请先概括整体表现，再按错题和未作答归纳主要失分点、知识薄弱项，逐题给出简要订正思路（不要直接贴完整答案），最后给出可执行的复习与练习建议；不要编造未提供的成绩或题目，用简体中文分点回答，控制在 600 字以内。",
            &prompt,
            1600,
        )
        .await
    }

    /// 教师端班级考试 AI 分析：只传聚合统计，不含学生姓名或学号。
    pub async fn analyze_exam_class(
        &self,
        user_id: &str,
        context: &ExamClassAiContext,
    ) -> DomainResult<String> {
        let prompt = build_exam_class_analysis_prompt(context);
        if prompt.chars().count() > MAX_ANALYSIS_PROMPT_CHARS {
            return Err(DomainError::invalid(
                "试卷内容过长，暂时无法生成班级 AI 分析",
            ));
        }
        self.complete_analysis(
            user_id,
            "本次是教师端班级考试分析：请根据统计和逐题正确率，先概括班级整体掌握情况与分数分布，再定位失分最多的题目和知识薄弱点，列出需要重点讲评的题目，最后给出分层教学与后续练习建议。不要编造学生姓名、成绩或未提供的题目，用简体中文分点回答，控制在 600 字以内。",
            &prompt,
            1600,
        )
        .await
    }

    /// 教师端主观题 AI 评分建议：只给参考分与理由，不修改系统成绩，最终由教师确认。
    pub async fn analyze_subjective_grading(
        &self,
        user_id: &str,
        context: &ExamSubjectiveAiContext,
    ) -> DomainResult<String> {
        let prompt = build_subjective_grading_prompt(context);
        if prompt.chars().count() > MAX_ANALYSIS_PROMPT_CHARS {
            return Err(DomainError::invalid(
                "主观题作答内容过长，暂时无法生成 AI 建议",
            ));
        }
        self.complete_analysis(
            user_id,
            "本次是教师端主观题 AI 评分建议。请逐题对照参考答案和评分关键词，判断学生作答的要点覆盖、理解准确度和表达完整度，给出参考得分（每题 0 或 0.5 或 1 分，并说明理由）与简短讲评建议；明确标注这些只是参考建议、最终分数由教师确认。不要编造未提供的答案或修改其他题目成绩，用简体中文分点回答，控制在 600 字以内。",
            &prompt,
            1600,
        )
        .await
    }

    /// 统一走本校小管理员配置的双线路 AI，并记录主/备/下线状态。
    async fn complete_analysis(
        &self,
        user_id: &str,
        task_prompt: &str,
        prompt: &str,
        max_tokens: u32,
    ) -> DomainResult<String> {
        let (school_id, cfg) = self.config_for(user_id).await?;
        let base_prompt = if cfg.system_prompt.trim().is_empty() {
            DEFAULT_SYSTEM_PROMPT
        } else {
            cfg.system_prompt.trim()
        };
        let system_prompt = format!("{base_prompt}\n\n{task_prompt}");
        let outcome = complete_with_fallback(
            self.analyzer.as_ref(),
            &cfg,
            &system_prompt,
            prompt,
            max_tokens,
        )
        .await;
        match &outcome {
            Ok((_, line)) => self.record_line(&school_id, *line),
            Err(_) => self.record_line(&school_id, AiLine::Down),
        }
        let (text, _) = outcome?;
        Ok(text)
    }

    /// 生成可判分题目草稿；不直接创建考试，教师必须预览/编辑后保存。
    pub async fn generate_exam(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        input: GenerateExamInput,
    ) -> DomainResult<Vec<DeckBlock>> {
        let (school_id, cfg, source, topic, count, kinds) =
            self.exam_source(teacher, course_id, &input).await?;
        let source_json =
            serde_json::to_string(&source).map_err(|e| DomainError::internal(e.to_string()))?;
        if source_json.chars().count() > MAX_SOURCE_CHARS {
            return Err(DomainError::invalid(
                "课件题目内容过长，请拆分课件或减少题目后重试",
            ));
        }
        let prompt = format!(
            "根据教师要求生成 {} 道可自动判分的练习题，只输出 JSON 数组，不要 markdown。\n题型：{}。\n要求：{}\n每项字段：type(single/multi/fill/qa)、q(题干)、options(选项字符串数组)、answer、keywords(问答题评分关键词数组)。\nsingle.answer 为 0 起始选项整数；multi.answer 为不重复且至少两项的选项下标数组；fill.answer 为非空字符串；qa.answer 为参考答案，keywords 为空时按开放题计分。\n题目素材（只作为参考，不得原样泄露标准答案到题干）：\n{}",
            count,
            kinds.join(","),
            topic,
            source_json
        );
        let outcome = complete_with_fallback(
            self.analyzer.as_ref(),
            &cfg,
            "你是严谨的教研命题助手。输出必须符合指定 JSON 结构，答案准确，题干不含答案。",
            &prompt,
            6000,
        )
        .await;
        match &outcome {
            Ok((_, line)) => self.record_line(&school_id, *line),
            Err(_) => self.record_line(&school_id, AiLine::Down),
        }
        let (text, _) = outcome?;
        parse_generated_blocks(&text, count)
    }
}

/// 双线路文本补全：主线路失败且备用线路可用时自动回退，返回文本与实际命中的线路。
pub async fn complete_with_fallback(
    analyzer: &dyn AiTextCompleter,
    cfg: &AiConfig,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
) -> DomainResult<(String, AiLine)> {
    run_with_fallback(cfg, |target| async move {
        analyzer
            .complete(&target, system_prompt, user_prompt, max_tokens)
            .await
    })
    .await
}

/// 双线路解题分析：主线路失败且备用线路可用时自动回退。
pub async fn analyze_with_fallback(
    analyzer: &dyn AiAnalyzer,
    cfg: &AiConfig,
    input: &AnalysisInput,
) -> DomainResult<(String, AiLine)> {
    run_with_fallback(cfg, |target| async move {
        analyzer.analyze(&target, input).await
    })
    .await
}

/// 通用主备回退：先主线，失败且备用齐全时再走备用。
/// 两条线路都失败时把双方原因合并返回（不暴露密钥或上游响应正文）。
async fn run_with_fallback<F, Fut>(cfg: &AiConfig, call: F) -> DomainResult<(String, AiLine)>
where
    F: Fn(AiConfig) -> Fut,
    Fut: std::future::Future<Output = DomainResult<String>>,
{
    let has_primary = cfg.primary_ready();
    let has_fallback = cfg.fallback_ready();
    if !has_primary && !has_fallback {
        return Err(DomainError::conflict(
            "AI 配置不完整，请管理员填写接口地址与模型名称",
        ));
    }
    if !has_primary {
        let text = call(cfg.fallback_config()).await?;
        return Ok((text, AiLine::Fallback));
    }
    match call(cfg.clone()).await {
        Ok(text) => Ok((text, AiLine::Primary)),
        Err(primary_err) if has_fallback => match call(cfg.fallback_config()).await {
            Ok(text) => Ok((text, AiLine::Fallback)),
            Err(fallback_err) => Err(combined_line_error(&primary_err, &fallback_err)),
        },
        Err(e) => Err(e),
    }
}

/// 去掉 `Internal` 的外层“内部错误：”前缀，便于把两条线路的原因拼成一条给管理员/学生看的提示。
fn error_text(err: &DomainError) -> String {
    match err {
        DomainError::Internal(msg) => msg.clone(),
        other => other.to_string(),
    }
}

fn combined_line_error(primary: &DomainError, fallback: &DomainError) -> DomainError {
    DomainError::internal(format!(
        "主线路不可用（{}），备用线路也不可用（{}）",
        error_text(primary),
        error_text(fallback)
    ))
}

/// 防止大课件把模型上下文和请求体撑爆；按 Unicode 字符计，与页面限制一致。
const MAX_SOURCE_CHARS: usize = 24_000;

/// 题干摘要：给生成题目生成稳定、可读的 id 片段（同一题干重生成时保持一致）。
fn question_digest(q: &str) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    q.hash(&mut hash);
    hash.finish()
}

fn strip_fence(raw: &str) -> &str {
    let s = raw.trim();
    let s = s
        .strip_prefix("```json")
        .or_else(|| s.strip_prefix("```"))
        .unwrap_or(s)
        .trim();
    s.strip_suffix("```").unwrap_or(s).trim()
}

/// 严格校验 AI 输出，防止不可判分或错误答案进入试卷。
pub fn parse_generated_blocks(raw: &str, expected_max: usize) -> DomainResult<Vec<DeckBlock>> {
    let value: Value = serde_json::from_str(strip_fence(raw))
        .map_err(|e| DomainError::invalid(format!("AI 返回的题目 JSON 无法解析：{e}")))?;
    let arr = value
        .as_array()
        .ok_or_else(|| DomainError::invalid("AI 题目格式应为数组"))?;
    if expected_max == 0 {
        return Err(DomainError::invalid("题目数量必须在 1–20 之间"));
    }
    if arr.len() > expected_max.min(20) {
        return Err(DomainError::invalid("AI 返回的题目数量不符合要求"));
    }
    if arr.is_empty() {
        return Err(DomainError::invalid(
            "AI 没有返回可用题目，请调整要求后重试",
        ));
    }
    let mut blocks = Vec::new();
    for (i, item) in arr.iter().enumerate() {
        let mut b: DeckBlock = serde_json::from_value(item.clone())
            .map_err(|e| DomainError::invalid(format!("第 {} 题结构错误：{e}", i + 1)))?;
        let q = b.q.as_deref().unwrap_or("").trim();
        if !b.is_question() || q.is_empty() || q.chars().count() > 2000 {
            return Err(DomainError::invalid(format!(
                "第 {} 题题干或题型无效",
                i + 1
            )));
        }
        match b.kind.as_str() {
            "single" => {
                if b.options.len() < 2
                    || b.options.len() > 8
                    || b.options.iter().any(|o| o.trim().is_empty())
                {
                    return Err(DomainError::invalid(format!("第 {} 题单选选项无效", i + 1)));
                }
                if !b
                    .answer
                    .as_ref()
                    .and_then(Value::as_u64)
                    .map(|n| n < b.options.len() as u64)
                    .unwrap_or(false)
                {
                    return Err(DomainError::invalid(format!("第 {} 题单选答案越界", i + 1)));
                }
                let answer = b.answer.as_ref().and_then(Value::as_u64).unwrap();
                if !grade_block(&b, &answer.to_string()) {
                    return Err(DomainError::invalid(format!(
                        "第 {} 题无法通过判分校验",
                        i + 1
                    )));
                }
            }
            "multi" => {
                if b.options.len() < 2
                    || b.options.len() > 8
                    || b.options.iter().any(|o| o.trim().is_empty())
                {
                    return Err(DomainError::invalid(format!("第 {} 题多选选项无效", i + 1)));
                }
                let mut seen = std::collections::HashSet::new();
                let valid = b
                    .answer
                    .as_ref()
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.len() >= 2
                            && a.iter().all(|v| {
                                v.as_u64()
                                    .map(|n| n < b.options.len() as u64 && seen.insert(n))
                                    .unwrap_or(false)
                            })
                    })
                    .unwrap_or(false);
                if !valid {
                    return Err(DomainError::invalid(format!("第 {} 题多选答案无效", i + 1)));
                }
                let mut indices: Vec<u64> = b
                    .answer
                    .as_ref()
                    .and_then(Value::as_array)
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_u64)
                    .collect();
                indices.sort_unstable();
                let answer = indices
                    .iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                if !grade_block(&b, &answer) {
                    return Err(DomainError::invalid(format!(
                        "第 {} 题无法通过判分校验",
                        i + 1
                    )));
                }
            }
            "fill" => {
                let valid = b
                    .answer
                    .as_ref()
                    .and_then(Value::as_str)
                    .map(|s| !s.trim().is_empty() && s.len() <= 2000)
                    .unwrap_or(false);
                if !valid {
                    return Err(DomainError::invalid(format!(
                        "第 {} 题填空答案无效或过长",
                        i + 1
                    )));
                }
            }
            "qa" => {
                if b.keywords.len() > 20 || b.keywords.iter().any(|k| k.chars().count() > 100) {
                    return Err(DomainError::invalid(format!(
                        "第 {} 题问答关键词无效",
                        i + 1
                    )));
                }
                // 评分关键词为空时 grade_block 对任何作答都判对（既有开放题的设计），
                // 但 AI 生成的题必须能判分，否则整卷成绩虚高，直接拒绝。
                if !block_is_gradeable(&b) {
                    return Err(DomainError::invalid(format!(
                        "第 {} 题问答题缺少评分关键词，无法判分",
                        i + 1
                    )));
                }
                let valid = b
                    .answer
                    .as_ref()
                    .and_then(Value::as_str)
                    .map(|s| !s.trim().is_empty() && s.len() <= 4000)
                    .unwrap_or(false);
                if !valid {
                    return Err(DomainError::invalid(format!(
                        "第 {} 题问答参考答案无效或过长",
                        i + 1
                    )));
                }
                // 参考答案本身必须能命中全部关键词，否则教师核对时会出现"标准答案被判错"。
                let std = b.answer.as_ref().and_then(Value::as_str).unwrap_or("");
                if !grade_block(&b, std) {
                    return Err(DomainError::invalid(format!(
                        "第 {} 题参考答案未包含评分关键词，无法通过判分校验",
                        i + 1
                    )));
                }
            }
            _ => unreachable!(),
        }
        if b.options.iter().any(|o| o.chars().count() > 500) {
            return Err(DomainError::invalid(format!("第 {} 题选项内容过长", i + 1)));
        }
        // 考试判分与作答都按 block.id 定位，空 id 会被判分逻辑过滤掉（等于白出这道题）。
        if b.id.trim().is_empty() {
            b.id = format!("ai-{}-{}", i + 1, question_digest(q));
        }
        blocks.push(b);
    }
    Ok(blocks)
}

/// 错题/考试 AI 分析输入上限。
const MAX_ANALYSIS_PROMPT_CHARS: usize = 24_000;

/// 组织错题本 AI 讲解输入：只含学生本人错题的题干、选项、作答、正确答案与已有解析。
fn build_wrong_question_analysis_prompt(question: &WrongQuestion) -> String {
    let kind_label = match question.q_type.as_str() {
        "single" => "单选题",
        "multi" => "多选题",
        "fill" => "填空题",
        "qa" => "问答题",
        "manual" => "自主录入错题",
        _ => "题目",
    };
    let source_label = match question.source.as_str() {
        "deck" => "课件题目",
        "exam" => "考试题目",
        "manual" => "自主录入",
        _ => "错题",
    };
    let options: Vec<String> = question
        .options_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
        .unwrap_or_default();
    let mut prompt = format!(
        "【错题来源】{} · {}\n【题干】\n{}\n",
        source_label,
        kind_label,
        clip_chars(question.stem.trim(), 8_000)
    );
    if !options.is_empty() {
        prompt.push_str("【选项】\n");
        for (i, option) in options.iter().enumerate() {
            prompt.push_str(&format!(
                "{}. {}\n",
                (b'A' + i as u8) as char,
                clip_chars(option.trim(), 500)
            ));
        }
    }
    let student_answer = question.my_answer.trim();
    prompt.push_str(&format!(
        "【学生答案】\n{}\n【正确答案】\n{}\n",
        if student_answer.is_empty() {
            "未作答".to_string()
        } else {
            clip_chars(student_answer, 4_000)
        },
        if question.correct_answer.trim().is_empty() {
            "（未提供标准答案，请根据题干和选项分析）".to_string()
        } else {
            clip_chars(question.correct_answer.trim(), 4_000)
        }
    ));
    if let Some(exp) = question
        .explanation
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        prompt.push_str(&format!("【已有解析】\n{}\n", clip_chars(exp, 4_000)));
    }
    prompt.push_str("请针对这道错题给出 AI 讲解，帮助学生真正理解并避免再错。");
    prompt
}

/// 组织结构化考试 AI 分析输入：仅当前学生本人成绩与作答。
fn build_exam_analysis_prompt(context: &ExamAiContext) -> String {
    let mut prompt = format!(
        "【考试名称】{}\n【得分】{} / {}\n【作答统计】共 {} 题，答对 {} 题，答错 {} 题，未作答 {} 题\n",
        clip_chars(context.title.trim(), 200),
        context.score,
        context.total,
        context.total,
        context.score,
        context.wrong_count,
        context.unanswered_count
    );
    if context.omitted > 0 {
        prompt.push_str(&format!(
            "（为控制长度，以下只列出重点题目，另有 {} 道题未展开。）\n",
            context.omitted
        ));
    }
    prompt.push_str("【题目与本人作答】\n");
    for q in &context.questions {
        let kind_label = match q.q_type.as_str() {
            "single" => "单选题",
            "multi" => "多选题",
            "fill" => "填空题",
            "qa" => "问答题",
            _ => "题目",
        };
        let status = if !q.answered {
            "未作答"
        } else if q.correct {
            "答对"
        } else {
            "答错"
        };
        prompt.push_str(&format!(
            "第{}题 [{}][{}]\n题干：{}\n",
            q.number,
            kind_label,
            status,
            clip_chars(q.stem.trim(), 700)
        ));
        if !q.options.is_empty() {
            let opts: Vec<String> = q
                .options
                .iter()
                .take(8)
                .enumerate()
                .map(|(i, option)| {
                    format!(
                        "{}. {}",
                        (b'A' + i as u8) as char,
                        clip_chars(option.trim(), 120)
                    )
                })
                .collect();
            prompt.push_str(&format!("选项：{}\n", opts.join("；")));
        }
        prompt.push_str(&format!(
            "学生答案：{}\n正确答案：{}\n",
            clip_chars(q.student_answer.trim(), 400),
            if q.correct_answer.trim().is_empty() {
                "（未提供标准答案）".to_string()
            } else {
                clip_chars(q.correct_answer.trim(), 400)
            }
        ));
    }
    prompt.push_str("请根据以上信息生成这场考试的 AI 分析，重点帮助学生订正错题和改进学习。");
    prompt
}

/// 组织教师端班级考试 AI 分析输入：仅聚合统计与题目正答情况。
fn build_exam_class_analysis_prompt(context: &ExamClassAiContext) -> String {
    let pass_rate = if context.student_count > 0 {
        context.pass_count as f64 / context.student_count as f64 * 100.0
    } else {
        0.0
    };
    let mut prompt = format!(
        "【考试名称】{}\n【已交卷人数】{} 人\n【满分】{} 分\n【平均分】{:.1} 分\n【最高分】{} 分\n【最低分】{} 分\n【及格人数】{} 人（及格率 {:.1}%）\n【分数分布（按得分率）】低于60%：{} 人；60%~79%：{} 人；80%及以上：{} 人\n",
        clip_chars(context.title.trim(), 200),
        context.student_count,
        context.full_score,
        context.average_score,
        context.highest_score,
        context.lowest_score,
        context.pass_count,
        pass_rate,
        context.score_bands[0],
        context.score_bands[1],
        context.score_bands[2]
    );
    if context.omitted > 0 {
        prompt.push_str(&format!(
            "（以下按正答率从低到高列出重点题目，另有 {} 道题未展开。）\n",
            context.omitted
        ));
    }
    prompt.push_str("【逐题情况】\n");
    for q in &context.questions {
        let kind_label = match q.q_type.as_str() {
            "single" => "单选题",
            "multi" => "多选题",
            "fill" => "填空题",
            "qa" => "问答题",
            _ => "题目",
        };
        let rate = if context.student_count > 0 {
            q.correct_count as f64 / context.student_count as f64 * 100.0
        } else {
            0.0
        };
        prompt.push_str(&format!(
            "第{}题 [{}] 正答 {} 人 / 答错 {} 人 / 未答 {} 人（正答率 {:.1}%）：{}\n",
            q.number,
            kind_label,
            q.correct_count,
            q.wrong_count,
            q.unanswered_count,
            rate,
            clip_chars(q.stem.trim(), 240)
        ));
    }
    prompt.push_str("请根据以上班级数据生成考试分析，供教师讲评和教学改进使用。");
    prompt
}

/// 组织教师端主观题 AI 评分建议输入：单份提交的问答题目、参考答案、关键词与作答。
fn build_subjective_grading_prompt(context: &ExamSubjectiveAiContext) -> String {
    let mut prompt = format!(
        "【考试名称】{}\n【说明】以下是一名学生的主观题作答，系统规则判分仅供参考。\n",
        clip_chars(context.title.trim(), 200)
    );
    if context.omitted > 0 {
        prompt.push_str(&format!(
            "（为控制长度只展开前若干道主观题，另有 {} 道题未展开。）\n",
            context.omitted
        ));
    }
    for item in &context.items {
        let status = if !item.answered {
            "未作答"
        } else if item.rule_correct {
            "系统规则初判正确"
        } else {
            "系统规则初判错误"
        };
        prompt.push_str(&format!(
            "第{}题 [问答题]（{}）\n题干：{}\n参考答案：{}\n评分关键词：{}\n学生作答：{}\n",
            item.number,
            status,
            clip_chars(item.stem.trim(), 700),
            if item.reference_answer.trim().is_empty() {
                "（未提供参考答案）".to_string()
            } else {
                clip_chars(item.reference_answer.trim(), 600)
            },
            if item.keywords.is_empty() {
                "（无关键词）".to_string()
            } else {
                clip_chars(&item.keywords.join(" / "), 400)
            },
            if item.student_answer.trim().is_empty() {
                "未作答".to_string()
            } else {
                clip_chars(item.student_answer.trim(), 800)
            }
        ));
    }
    prompt
        .push_str("请逐题给出 AI 评分参考建议（0/0.5/1 分及理由），供教师人工确认，不要直接改分。");
    prompt
}

/// 编程 AI 分析输入上限，避免题目/代码/样例撑爆模型上下文。
const MAX_PROGRAMMING_PROMPT_CHARS: usize = 24_000;
const MAX_PROGRAMMING_DESC_CHARS: usize = 8_000;
const MAX_PROGRAMMING_CODE_CHARS: usize = 12_000;
const MAX_PROGRAMMING_SAMPLE_CHARS: usize = 600;
const MAX_PROGRAMMING_SAMPLES: usize = 3;

fn clip_chars(raw: &str, max: usize) -> String {
    if raw.chars().count() <= max {
        return raw.to_string();
    }
    let mut out: String = raw.chars().take(max).collect();
    out.push_str("\n…（已截断）");
    out
}

/// 组织编程练习分析输入：只含题目、公开样例、当前语言与当前代码。
fn build_programming_analysis_prompt(
    title: &str,
    description: &str,
    language: &str,
    source_code: &str,
    samples: &[ProgrammingSample],
) -> String {
    let mut prompt = format!(
        "【题目标题】{}\n【难度提示】按题目描述分析\n【所选语言】{}\n【题目描述】\n{}\n",
        clip_chars(title.trim(), 200),
        language,
        clip_chars(description.trim(), MAX_PROGRAMMING_DESC_CHARS)
    );
    if !samples.is_empty() {
        prompt.push_str("【公开样例】\n");
        for (i, sample) in samples.iter().take(MAX_PROGRAMMING_SAMPLES).enumerate() {
            prompt.push_str(&format!(
                "样例 {}：输入\n{}\n输出\n{}\n",
                i + 1,
                clip_chars(&sample.input, MAX_PROGRAMMING_SAMPLE_CHARS),
                clip_chars(&sample.expected_output, MAX_PROGRAMMING_SAMPLE_CHARS)
            ));
        }
    }
    if source_code.is_empty() {
        prompt.push_str("【学生当前代码】（尚未编写代码，请主要讲解解题思路与分步做法）\n");
    } else {
        prompt.push_str(&format!(
            "【学生当前代码（{}）】\n{}\n",
            language,
            clip_chars(source_code, MAX_PROGRAMMING_CODE_CHARS)
        ));
    }
    prompt.push_str("请分析这道编程题，帮助学生理解思路并改进当前代码。");
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dual_line_cfg() -> AiConfig {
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

    /// 双线路顺序：主线路成功不调用备用；主线路失败自动回退备用；两线都失败合并报错。
    #[tokio::test]
    async fn dual_line_prefers_primary_and_falls_back_on_failure() {
        let cfg = dual_line_cfg();
        let calls = Arc::new(Mutex::new(Vec::<String>::new()));

        let calls_ok = calls.clone();
        let (text, line) = run_with_fallback(&cfg, move |target| {
            let calls = calls_ok.clone();
            async move {
                calls.lock().unwrap().push(target.base_url.clone());
                Ok("primary-text".to_string())
            }
        })
        .await
        .unwrap();
        assert_eq!((text.as_str(), line), ("primary-text", AiLine::Primary));
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            ["http://127.0.0.1:23456/v1"]
        );

        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen_fb = seen.clone();
        let (text, line) = run_with_fallback(&cfg, move |target| {
            let seen = seen_fb.clone();
            async move {
                seen.lock().unwrap().push(target.base_url.clone());
                if target.base_url.starts_with("http://127.0.0.1") {
                    Err(DomainError::internal("无法连接 AI 接口地址"))
                } else {
                    Ok("fallback-text".to_string())
                }
            }
        })
        .await
        .unwrap();
        assert_eq!((text.as_str(), line), ("fallback-text", AiLine::Fallback));
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            ["http://127.0.0.1:23456/v1", "https://api.deepseek.com/v1"]
        );

        let err = run_with_fallback(&cfg, |_target| async move {
            Err::<String, _>(DomainError::internal("AI 接口触发限流"))
        })
        .await
        .unwrap_err();
        assert_eq!(
            error_text(&err),
            "主线路不可用（AI 接口触发限流），备用线路也不可用（AI 接口触发限流）"
        );
    }

    /// 只配置备用线路（公网 API）时直接走备用；两条线路都不完整时拒绝调用。
    #[tokio::test]
    async fn fallback_only_and_empty_config_behaviour() {
        let mut cfg = dual_line_cfg();
        cfg.base_url.clear();
        cfg.model.clear();
        let (text, line) = run_with_fallback(&cfg, |target| async move {
            assert_eq!(target.base_url, "https://api.deepseek.com/v1");
            assert_eq!(target.model, "deepseek-chat");
            Ok("fallback-only".to_string())
        })
        .await
        .unwrap();
        assert_eq!((text.as_str(), line), ("fallback-only", AiLine::Fallback));

        let mut empty = dual_line_cfg();
        empty.base_url.clear();
        empty.model.clear();
        empty.fallback_base_url.clear();
        empty.fallback_model.clear();
        assert!(
            run_with_fallback(&empty, |_t| async { Ok("x".to_string()) })
                .await
                .is_err()
        );
    }

    #[test]
    fn generated_questions_validate_answers_and_types() {
        let raw = r#"[{"type":"single","q":"1+1=?","options":["1","2"],"answer":1},{"type":"multi","q":"哪些是偶数?","options":["1","2","4"],"answer":[1,2]},{"type":"fill","q":"北京是中国的__","answer":"首都"},{"type":"qa","q":"说明加水的好处","answer":"补充水分","keywords":["水分"]}]"#;
        let blocks = parse_generated_blocks(raw, 4).unwrap();
        assert_eq!(blocks.len(), 4);
        assert!(grade_block(&blocks[0], "1"));
        assert!(grade_block(&blocks[1], "2,1"));
        assert!(grade_block(&blocks[2], "首都"));
        assert!(grade_block(&blocks[3], "补充水分"));
    }

    #[test]
    fn rejects_out_of_range_and_duplicate_answers() {
        assert!(parse_generated_blocks(
            r#"[{"type":"single","q":"q","options":["a","b"],"answer":2}]"#,
            1
        )
        .is_err());
        assert!(parse_generated_blocks(
            r#"[{"type":"multi","q":"q","options":["a","b"],"answer":[0,0]}]"#,
            1
        )
        .is_err());
        assert!(parse_generated_blocks(r#"[{"type":"fill","q":"q","answer":""}]"#, 1).is_err());
        assert!(parse_generated_blocks("not json", 1).is_err());
        assert!(parse_generated_blocks("[]", 0).is_err());
    }

    #[test]
    fn rejects_oversized_generated_content() {
        let long_option = "x".repeat(501);
        let raw = serde_json::json!([{
            "type": "single", "q": "q", "options": [long_option, "b"], "answer": 0
        }])
        .to_string();
        assert!(parse_generated_blocks(&raw, 1).is_err());

        let long_answer = "x".repeat(4001);
        let raw = serde_json::json!([{
            "type": "qa", "q": "q", "options": [], "answer": long_answer
        }])
        .to_string();
        assert!(parse_generated_blocks(&raw, 1).is_err());
    }

    /// 考试判分按 block.id 定位并过滤空 id；生成题目必须自带唯一 id，否则整题不计分。
    #[test]
    fn generated_blocks_get_unique_non_empty_ids() {
        let raw = r#"[{"type":"single","q":"1+1=?","options":["1","2"],"answer":1},{"type":"single","q":"1+1=?","options":["1","2"],"answer":1},{"type":"fill","q":"中国的首都是__","answer":"北京"}]"#;
        let blocks = parse_generated_blocks(raw, 3).unwrap();
        assert_eq!(blocks.len(), 3);
        for b in &blocks {
            assert!(!b.id.trim().is_empty(), "生成题目必须有 id：{b:?}");
        }
        let mut ids: Vec<&str> = blocks.iter().map(|b| b.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 3, "同卷题目 id 必须互不相同");
    }

    /// 空关键词在既有判分里等于"任何作答都对"，生成的题必须被拒绝，否则整卷成绩虚高。
    #[test]
    fn rejects_qa_without_usable_keywords() {
        let raw = r#"[{"type":"qa","q":"谈谈你的看法","answer":"示例答案"}]"#;
        assert!(parse_generated_blocks(raw, 1).is_err());

        // 只有空白关键词同样不可判分
        let raw =
            r#"[{"type":"qa","q":"谈谈你的看法","answer":"示例答案","keywords":["  ","\t"]}]"#;
        assert!(parse_generated_blocks(raw, 1).is_err());
    }

    /// 参考答案本身必须能命中关键词，否则教师核对时会看到"标准答案被判错"。
    #[test]
    fn rejects_qa_answer_missing_keywords() {
        let raw =
            r#"[{"type":"qa","q":"说明光合作用","answer":"植物制造有机物","keywords":["叶绿体"]}]"#;
        assert!(parse_generated_blocks(raw, 1).is_err());

        let raw = r#"[{"type":"qa","q":"说明光合作用","answer":"植物用叶绿体制造有机物","keywords":["叶绿体","有机物"]}]"#;
        assert!(parse_generated_blocks(raw, 1).is_ok());
    }

    #[test]
    fn programming_analysis_prompt_contains_public_context_only() {
        let samples = vec![ProgrammingSample {
            input: "2 3".into(),
            expected_output: "5".into(),
        }];
        let p = build_programming_analysis_prompt(
            "两数之和",
            "读入两个整数输出和",
            "Python",
            "a, b = map(int, input().split())",
            &samples,
        );
        assert!(p.contains("两数之和"));
        assert!(p.contains("公开样例"));
        assert!(p.contains("2 3"));
        assert!(p.contains("Python"));
        assert!(p.contains("input().split()"));
    }

    #[test]
    fn programming_analysis_prompt_is_bounded_and_handles_empty_code() {
        let huge = "x".repeat(100_000);
        let samples = vec![ProgrammingSample {
            input: "a".repeat(50_000),
            expected_output: "b".repeat(50_000),
        }];
        let p = build_programming_analysis_prompt(
            &huge,
            &huge,
            "C++",
            "",
            &[
                samples.clone(),
                samples.clone(),
                samples.clone(),
                samples.clone(),
            ]
            .concat(),
        );
        assert!(p.chars().count() < 24_001);
        assert!(p.contains("尚未编写代码"));
        assert!(p.contains("已截断"));
        assert!(p.matches("样例 ").count() <= 3);
    }

    #[test]
    fn wrong_question_prompt_contains_student_answer_and_options() {
        let q = WrongQuestion {
            id: 1,
            student_key: "20260101".into(),
            student_name: "测试学生".into(),
            course_id: Some("c1".into()),
            source: "deck".into(),
            source_id: "m1".into(),
            question_id: "q1".into(),
            q_type: "single".into(),
            stem: "1+1=?".into(),
            options_json: Some(r#"["1","2","3"]"#.into()),
            correct_answer: "2".into(),
            explanation: Some("基础加法".into()),
            my_answer: "3".into(),
            status: "active".into(),
            created_at: chrono::Utc::now(),
        };
        let p = build_wrong_question_analysis_prompt(&q);
        assert!(p.contains("1+1=?"));
        assert!(p.contains("A. 1"));
        assert!(p.contains("学生答案"));
        assert!(p.contains("3"));
        assert!(p.contains("基础加法"));
    }

    #[test]
    fn exam_prompt_includes_own_stats_and_marks_omitted() {
        let ctx = ExamAiContext {
            title: "信息技术测验".into(),
            score: 1,
            total: 2,
            wrong_count: 1,
            unanswered_count: 0,
            omitted: 1,
            questions: vec![crate::exam::ExamAiQuestion {
                number: 1,
                q_type: "single".into(),
                stem: "哪个是输入设备？".into(),
                options: vec!["键盘".into(), "显示器".into()],
                student_answer: "显示器".into(),
                correct_answer: "键盘".into(),
                answered: true,
                correct: false,
            }],
        };
        let p = build_exam_analysis_prompt(&ctx);
        assert!(p.contains("信息技术测验"));
        assert!(p.contains("得分】1 / 2"));
        assert!(p.contains("答错 1 题"));
        assert!(p.contains("只列出重点题目"));
        assert!(p.contains("学生答案：显示器"));
    }

    #[test]
    fn class_exam_prompt_contains_aggregates_without_student_identity() {
        let ctx = ExamClassAiContext {
            title: "期中测验".into(),
            student_count: 3,
            total_questions: 2,
            full_score: 2,
            average_score: 1.333,
            highest_score: 2,
            lowest_score: 0,
            pass_count: 2,
            score_bands: [1, 1, 1],
            omitted: 1,
            questions: vec![crate::exam::ExamClassQuestionStat {
                number: 2,
                q_type: "qa".into(),
                stem: "说说什么是算法".into(),
                correct_count: 1,
                wrong_count: 1,
                unanswered_count: 1,
            }],
        };
        let p = build_exam_class_analysis_prompt(&ctx);
        assert!(p.contains("期中测验"));
        assert!(p.contains("已交卷人数】3 人"));
        assert!(p.contains("平均分】1.3 分"));
        assert!(p.contains("正答率 33.3%"));
        assert!(p.contains("只列出重点题目") || p.contains("未展开"));
        assert!(p.contains("第2题 [问答题]"));
    }

    #[test]
    fn subjective_prompt_contains_reference_keywords_and_rule_status() {
        let ctx = ExamSubjectiveAiContext {
            title: "期中测验".into(),
            omitted: 0,
            items: vec![crate::exam::ExamSubjectiveItem {
                number: 3,
                stem: "说明输入与输出的区别".into(),
                reference_answer: "输入是数据进入计算机，输出是结果呈现".into(),
                keywords: vec!["输入".into(), "输出".into()],
                student_answer: "输入是键盘，输出是显示器".into(),
                answered: true,
                rule_correct: false,
            }],
        };
        let p = build_subjective_grading_prompt(&ctx);
        assert!(p.contains("第3题 [问答题]（系统规则初判错误）"));
        assert!(p.contains("参考答案：输入是数据进入计算机"));
        assert!(p.contains("评分关键词：输入 / 输出"));
        assert!(p.contains("学生作答：输入是键盘，输出是显示器"));
    }
}
