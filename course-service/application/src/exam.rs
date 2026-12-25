//! 考试用例：教师设置考试 / 上传试卷自动出题 / 学生开考与倒计时交卷 / 成绩。
//! 题目结构与判分复用课件同一套（DeckDoc + grade_block），保证口径一致。
use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use domain::course::CourseId;
use domain::error::{DomainError, DomainResult};
use domain::exam::{Exam, ExamQuestionResult, ExamStatus, ExamSubmission};
use domain::ports::PaperParser;
use domain::repository::{
    AiConfigRepository, CourseRepository, ExamRepository, ExamSubmissionRepository,
    RosterRepository, WrongQuestionRepository,
};
use domain::user::{Role, TeacherAccount};
use domain::wrong_question::SOURCE_EXAM;
use serde_json::{json, Value};

use crate::deck::{grade_block, wrong_question_from_block};
use crate::grade::GradeService;
use crate::upload::UploadService;

/// 修改考试的入参（None 表示不动）。
pub struct ExamUpdate {
    pub title: Option<String>,
    pub duration_min: Option<u32>,
    pub status: Option<ExamStatus>,
    pub doc_json: Option<String>,
}

/// 学生开考回执：提交 id + 服务端权威截止时间 + 脱敏题目（不含答案）。
pub struct ExamStart {
    pub submission: ExamSubmission,
    pub duration_min: u32,
    pub ends_at: DateTime<Utc>,
    pub questions_json: String,
}

/// 交卷回执。
pub struct ExamSubmitResult {
    pub score: i32,
    pub total: i32,
    pub late: bool,
    pub auto_submitted: bool,
    pub submitted_at: DateTime<Utc>,
}

/// 保存草稿的用例入参，集中承载身份、考试和乐观锁版本信息。
///
/// 这些字段必须由 handler 从路径、登录态和请求体显式组合，不能让学生通过请求体覆盖登录身份。
pub struct SaveDraftInput {
    pub course_id: String,
    pub exam_id: String,
    pub submission_id: String,
    pub student_key: String,
    pub student_name: String,
    pub items: Vec<(String, String)>,
    pub expected_version: i64,
}

/// 草稿保存回执：版本号用于客户端串行化后续保存。
pub struct ExamDraftSaved {
    pub version: i64,
    pub saved_at: DateTime<Utc>,
}

const MAX_DRAFT_ITEMS: usize = 1000;
const MAX_DRAFT_VALUE_CHARS: usize = 20_000;
const MAX_DRAFT_JSON_CHARS: usize = 1_000_000;

fn validate_draft_items(items: &[(String, String)]) -> DomainResult<()> {
    if items.len() > MAX_DRAFT_ITEMS {
        return Err(DomainError::invalid("答案条目过多"));
    }
    for (qid, value) in items {
        if qid.is_empty() || qid.chars().count() > 128 {
            return Err(DomainError::invalid("题目编号不合法"));
        }
        if value.chars().count() > MAX_DRAFT_VALUE_CHARS {
            return Err(DomainError::invalid("单题答案过长"));
        }
    }
    Ok(())
}

fn items_to_json(items: &[(String, String)]) -> DomainResult<String> {
    let raw = serde_json::to_string(
        &items
            .iter()
            .map(|(q, v)| json!({ "qid": q, "value": v }))
            .collect::<Vec<_>>(),
    )
    .map_err(|e| DomainError::internal(e.to_string()))?;
    if raw.chars().count() > MAX_DRAFT_JSON_CHARS {
        return Err(DomainError::invalid("答案总长度过大"));
    }
    Ok(raw)
}

fn items_from_json(raw: &str) -> DomainResult<Vec<(String, String)>> {
    let values: Vec<Value> = serde_json::from_str(raw).unwrap_or_default();
    let mut out = Vec::with_capacity(values.len());
    for v in values {
        let qid = v.get("qid").and_then(Value::as_str).unwrap_or_default();
        let value = v.get("value").and_then(Value::as_str).unwrap_or_default();
        if !qid.is_empty() {
            out.push((qid.to_string(), value.to_string()));
        }
    }
    Ok(out)
}

fn result_from_sub(sub: &ExamSubmission) -> ExamSubmitResult {
    ExamSubmitResult {
        score: sub.score,
        total: sub.total,
        late: sub.late,
        auto_submitted: sub.auto_submitted,
        submitted_at: sub.submitted_at.unwrap_or_else(Utc::now),
    }
}

/// 学生本人一场考试的 AI 分析上下文（只从本人提交生成，不含其他学生数据）。
#[derive(Debug, Clone)]
pub struct ExamAiContext {
    pub title: String,
    pub score: i32,
    pub total: i32,
    pub wrong_count: usize,
    pub unanswered_count: usize,
    pub questions: Vec<ExamAiQuestion>,
    pub omitted: usize,
}

#[derive(Debug, Clone)]
pub struct ExamAiQuestion {
    pub number: usize,
    pub q_type: String,
    pub stem: String,
    pub options: Vec<String>,
    pub student_answer: String,
    pub correct_answer: String,
    pub answered: bool,
    pub correct: bool,
}

/// 教师端班级考试 AI 分析上下文（只看聚合统计，不带学生姓名或学号）。
#[derive(Debug, Clone)]
pub struct ExamClassAiContext {
    pub title: String,
    pub student_count: usize,
    pub total_questions: usize,
    pub full_score: i32,
    pub average_score: f64,
    pub highest_score: i32,
    pub lowest_score: i32,
    pub pass_count: usize,
    pub score_bands: [usize; 3],
    pub questions: Vec<ExamClassQuestionStat>,
    pub omitted: usize,
}

#[derive(Debug, Clone)]
pub struct ExamClassQuestionStat {
    pub number: usize,
    pub q_type: String,
    pub stem: String,
    pub correct_count: usize,
    pub wrong_count: usize,
    pub unanswered_count: usize,
}

/// 教师端单份提交的主观题 AI 评分建议上下文。
#[derive(Debug, Clone)]
pub struct ExamSubjectiveAiContext {
    pub title: String,
    pub items: Vec<ExamSubjectiveItem>,
    pub omitted: usize,
}

#[derive(Debug, Clone)]
pub struct ExamSubjectiveItem {
    pub number: usize,
    pub stem: String,
    pub reference_answer: String,
    pub keywords: Vec<String>,
    pub student_answer: String,
    pub answered: bool,
    pub rule_correct: bool,
}

const MAX_EXAM_AI_QUESTIONS: usize = 30;
const MAX_CLASS_AI_QUESTIONS: usize = 20;
const MAX_SUBJECTIVE_AI_ITEMS: usize = 10;

/// 把学生作答下标转成可读文字；未作答返回“未作答”。
fn display_student_answer(block: &crate::deck::DeckBlock, raw: &str) -> String {
    let value = raw.trim();
    if value.is_empty() {
        return "未作答".to_string();
    }
    match block.kind.as_str() {
        "single" => value
            .parse::<usize>()
            .ok()
            .and_then(|i| block.options.get(i))
            .cloned()
            .unwrap_or_else(|| value.to_string()),
        "multi" => value
            .split([',', '，', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                s.parse::<usize>()
                    .ok()
                    .and_then(|i| block.options.get(i))
                    .cloned()
                    .unwrap_or_else(|| s.to_string())
            })
            .collect::<Vec<_>>()
            .join("、"),
        _ => value.to_string(),
    }
}

pub struct ExamService {
    courses: Arc<dyn CourseRepository>,
    exams: Arc<dyn ExamRepository>,
    subs: Arc<dyn ExamSubmissionRepository>,
    roster: Arc<dyn RosterRepository>,
    uploads: Arc<UploadService>,
    paper: Arc<dyn PaperParser>,
    ai: Arc<dyn domain::ai::AiAnalyzer>,
    ai_configs: Arc<dyn AiConfigRepository>,
    wrong_questions: Arc<dyn WrongQuestionRepository>,
    /// 成绩台账：交卷判分后自动写入（source=online），失败只告警不回滚交卷
    grades: Arc<GradeService>,
}

impl ExamService {
    // 依赖都是考试用例必需（课程/考试/提交/名册/上传/试卷解析/AI 配置/错题本/成绩台账）
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        courses: Arc<dyn CourseRepository>,
        exams: Arc<dyn ExamRepository>,
        subs: Arc<dyn ExamSubmissionRepository>,
        roster: Arc<dyn RosterRepository>,
        uploads: Arc<UploadService>,
        paper: Arc<dyn PaperParser>,
        ai: Arc<dyn domain::ai::AiAnalyzer>,
        ai_configs: Arc<dyn AiConfigRepository>,
        wrong_questions: Arc<dyn WrongQuestionRepository>,
        grades: Arc<GradeService>,
    ) -> Self {
        Self {
            courses,
            exams,
            subs,
            roster,
            uploads,
            paper,
            ai,
            ai_configs,
            wrong_questions,
            grades,
        }
    }

    async fn owned_course(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<CourseId> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        Ok(cid)
    }

    async fn owned_exam(&self, teacher: &TeacherAccount, exam_id: &str) -> DomainResult<Exam> {
        let e = self
            .exams
            .find(exam_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.owned_course(teacher, &e.course_id).await?;
        Ok(e)
    }

    pub async fn create(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        title: &str,
        duration_min: u32,
        doc_json: &str,
    ) -> DomainResult<Exam> {
        let cid = self.owned_course(teacher, course_id).await?;
        let e = Exam {
            id: uuid::Uuid::new_v4().simple().to_string(),
            course_id: cid.as_str().to_string(),
            title: Exam::validate_title(title)?,
            duration_min: Exam::validate_duration(duration_min)?,
            status: ExamStatus::Draft,
            doc_json: {
                Exam::validate_doc(doc_json)?;
                crate::deck::validate_exam_doc(doc_json)?;
                doc_json.to_string()
            },
            paper_file_id: None,
            created_at: Utc::now(),
            updated_at: None,
        };
        self.exams.insert(&e).await?;
        Ok(e)
    }

    pub async fn update(
        &self,
        teacher: &TeacherAccount,
        exam_id: &str,
        p: ExamUpdate,
    ) -> DomainResult<Exam> {
        let mut e = self.owned_exam(teacher, exam_id).await?;
        if let Some(t) = p.title {
            e.title = Exam::validate_title(&t)?;
        }
        if let Some(d) = p.duration_min {
            e.duration_min = Exam::validate_duration(d)?;
        }
        if let Some(s) = p.status {
            e.status = s;
        }
        if let Some(d) = p.doc_json {
            Exam::validate_doc(&d)?;
            e.doc_json = d;
        }
        // 新写入和旧题更新共用结构校验，防止恶意题号/题型进入属性模板。
        crate::deck::validate_exam_doc(&e.doc_json)?;
        self.exams.update(&e).await?;
        Ok(e)
    }

    pub async fn delete(&self, teacher: &TeacherAccount, exam_id: &str) -> DomainResult<()> {
        self.owned_exam(teacher, exam_id).await?;
        self.subs.delete_by_exam(exam_id).await?;
        self.exams.delete(exam_id).await
    }

    pub async fn list_teacher(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<Vec<Exam>> {
        self.owned_course(teacher, course_id).await?;
        self.exams.list_by_course(course_id).await
    }

    pub async fn submissions(
        &self,
        teacher: &TeacherAccount,
        exam_id: &str,
    ) -> DomainResult<Vec<ExamSubmission>> {
        self.owned_exam(teacher, exam_id).await?;
        self.subs.list_by_exam(exam_id).await
    }

    /// 教师考试列表及其已交卷人数：先校验课程归属，再复用同一批考试 ID 做聚合。
    pub async fn list_teacher_with_submitted_counts(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<(Vec<Exam>, std::collections::HashMap<String, i64>)> {
        self.owned_course(teacher, course_id).await?;
        let exams = self.exams.list_by_course(course_id).await?;
        let exam_ids: Vec<String> = exams.iter().map(|exam| exam.id.clone()).collect();
        let counts = self.subs.count_submitted_by_exams(&exam_ids).await?;
        Ok((exams, counts))
    }

    /// 上传试卷 → 题目结构 JSON。docx/txt 走启发式切题；图片走多模态 AI 识别。
    pub async fn parse_paper(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        file_id: &str,
    ) -> DomainResult<String> {
        self.owned_course(teacher, course_id).await?;
        let (file, bytes) = self
            .uploads
            .content(file_id, crate::upload::FileView::Staff(teacher))
            .await?;
        if file.course_id.as_str() != course_id {
            return Err(DomainError::invalid("试卷文件不属于这门课程"));
        }
        let ext = std::path::Path::new(&file.original_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_image = matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
        );
        let doc = if is_image {
            let cfg = self.ai_configs.load().await?.ok_or(DomainError::invalid(
                "图片识别需管理员先在后台配置并启用 AI 接口",
            ))?;
            if !cfg.ready() {
                return Err(DomainError::invalid(
                    "图片识别需管理员先在后台配置并启用 AI 接口（多模态模型）",
                ));
            }
            let mime = match ext.as_str() {
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                "bmp" => "image/bmp",
                "gif" => "image/gif",
                _ => "image/png",
            };
            let raw = self.ai.vision_questions(&cfg, &bytes, mime).await?;
            vision_to_doc(&raw)?
        } else {
            let text = self.paper.extract_text(&file.original_name, &bytes)?;
            text_to_doc(&text)?
        };
        // 试卷（含答案）解析成功后一律转成学生不可见：它只该留在教师侧。
        // 分类仍是 material，但 visible=0，学生资料列表与 raw 下载都拿不到。
        self.uploads.set_visible(teacher, file_id, false).await?;
        Ok(doc)
    }

    /// 学生可见的考试列表（开放/关闭；草稿隐藏），附带本人提交状态。
    pub async fn list_student(
        &self,
        course_id: &str,
        student_key: Option<&str>,
        expect_name: Option<&str>,
    ) -> DomainResult<Vec<(Exam, Option<ExamSubmission>)>> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        let key = student_key.map(domain::deck::DeckAnswer::normalize_student_key);
        let exams = self.exams.list_by_course(course_id).await?;
        let visible_exams: Vec<Exam> = exams
            .into_iter()
            .filter(|e| e.status != ExamStatus::Draft)
            .collect();
        let submissions = match &key {
            Some(k) if !k.is_empty() => {
                let exam_ids: Vec<String> = visible_exams.iter().map(|e| e.id.clone()).collect();
                self.subs.find_by_exams_student(&exam_ids, k).await?
            }
            _ => HashMap::new(),
        };
        let mut out = Vec::with_capacity(visible_exams.len());
        for e in visible_exams {
            let mut mine = submissions.get(&e.id).cloned();
            // 匿名通道：姓名对不上就不回传这份提交（否则知道学号即可看到别人成绩）
            if let (Some(expect), Some(sub)) = (expect_name, mine.as_ref()) {
                if !domain::deck::name_matches(expect, &sub.student_name) {
                    mine = None;
                }
            }
            out.push((e, mine));
        }
        Ok(out)
    }

    /// 开考：服务端记录 started_at，倒计时以 ends_at 为准；已交卷拒绝，未交卷续考。
    pub async fn start(
        &self,
        course_id: &str,
        exam_id: &str,
        student_key: &str,
        student_name: &str,
    ) -> DomainResult<ExamStart> {
        let e = self
            .exams
            .find(exam_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if e.course_id != course_id {
            return Err(DomainError::NotFound);
        }
        if !e.accepts_students() {
            return Err(DomainError::invalid("这场考试当前未开放"));
        }
        let key = domain::deck::DeckAnswer::normalize_student_key(student_key);
        let name = student_name.trim().to_string();
        if key.is_empty() || key.chars().count() > domain::deck::DeckAnswer::MAX_STUDENT_KEY {
            return Err(DomainError::invalid("请填写 1~64 个字符的学号或姓名"));
        }
        if name.is_empty() || name.chars().count() > domain::deck::DeckAnswer::MAX_STUDENT_NAME {
            return Err(DomainError::invalid("请填写 1~60 个字符的姓名"));
        }
        // 已编入课程名册的学号，首次开考就要姓名匹配，避免匿名抢注别人的答卷
        crate::identity::assert_roster_name(self.roster.as_ref(), course_id, &key, &name).await?;
        let sub = match self.subs.find_by_exam_student(exam_id, &key).await? {
            Some(s) => {
                // 防冒名续考：同一学号的姓名必须与首次开考一致，否则会顶掉别人的倒计时与答卷
                if !domain::deck::name_matches(&name, &s.student_name) {
                    return Err(DomainError::Forbidden);
                }
                if s.is_submitted() {
                    return Err(DomainError::invalid("你已交卷，不能重复开考"));
                }
                s
            }
            None => {
                let s = ExamSubmission {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    exam_id: exam_id.to_string(),
                    student_key: key,
                    student_name: name.clone(),
                    started_at: Utc::now(),
                    submitted_at: None,
                    answers_json: "[]".to_string(),
                    draft_answers_json: "[]".to_string(),
                    draft_saved_at: None,
                    draft_version: 0,
                    score: 0,
                    total: 0,
                    late: false,
                    auto_submitted: false,
                };
                match self.subs.insert(&s).await {
                    Ok(()) => s,
                    Err(DomainError::Conflict(_)) => {
                        // 并发请求可能同时观察到不存在；唯一键决出胜者后重读并复用，
                        // 仍严格校验姓名与提交状态，避免把冲突误当作开考成功。
                        let existing = self
                            .subs
                            .find_by_exam_student(exam_id, &s.student_key)
                            .await?
                            .ok_or_else(|| DomainError::conflict("开考状态已变化，请重试"))?;
                        if !domain::deck::name_matches(&name, &existing.student_name) {
                            return Err(DomainError::Forbidden);
                        }
                        if existing.is_submitted() {
                            return Err(DomainError::invalid("你已交卷，不能重复开考"));
                        }
                        existing
                    }
                    Err(err) => return Err(err),
                }
            }
        };
        let ends_at = sub.ends_at(e.duration_min);
        Ok(ExamStart {
            submission: sub,
            duration_min: e.duration_min,
            ends_at,
            questions_json: student_questions(&e.doc_json)?,
        })
    }

    /// 交卷：服务端判分；超过 ends_at 记 late（倒计时归零由前端自动触发交卷）。
    pub async fn submit(
        &self,
        course_id: &str,
        exam_id: &str,
        submission_id: &str,
        student_key: &str,
        student_name: &str,
        items: &[(String, String)],
    ) -> DomainResult<ExamSubmitResult> {
        validate_draft_items(items)?;
        let e = self
            .exams
            .find(exam_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if e.course_id != course_id {
            return Err(DomainError::NotFound);
        }
        let sub = self
            .subs
            .find(submission_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let key = domain::deck::DeckAnswer::normalize_student_key(student_key);
        if sub.exam_id != exam_id || sub.student_key != key {
            return Err(DomainError::Forbidden);
        }
        // 防冒名交卷：姓名必须与开考时登记的一致（登录态下由账号姓名顶替，不信任 body）
        if !domain::deck::name_matches(student_name, &sub.student_name) {
            return Err(DomainError::Forbidden);
        }
        // 交卷是幂等的：前端“到点自动交卷”和服务端巡检可能同时到达，
        // 已交卷就返回已有结果，不把学生已经成功的交卷显示成失败。
        if sub.is_submitted() {
            return Ok(result_from_sub(&sub));
        }
        self.finalize(&e, sub, items, false).await
    }

    /// 保存作答草稿：只落库、不判分、不改 submitted_at。
    ///
    /// 身份与考试标识由 handler 显式组装成 [`SaveDraftInput`]，本方法不信任请求体里的学号或姓名。
    pub async fn save_draft(&self, input: SaveDraftInput) -> DomainResult<ExamDraftSaved> {
        validate_draft_items(&input.items)?;
        let e = self
            .exams
            .find(&input.exam_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if e.course_id != input.course_id {
            return Err(DomainError::NotFound);
        }
        let mut sub = self
            .subs
            .find(&input.submission_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let key = domain::deck::DeckAnswer::normalize_student_key(&input.student_key);
        if sub.exam_id != input.exam_id || sub.student_key != key {
            return Err(DomainError::Forbidden);
        }
        if !domain::deck::name_matches(&input.student_name, &sub.student_name) {
            return Err(DomainError::Forbidden);
        }
        if sub.is_submitted() {
            return Err(DomainError::conflict("这份试卷已交卷"));
        }
        if input.expected_version < 0 || input.expected_version != sub.draft_version {
            return Err(DomainError::conflict("草稿已在别处更新，请刷新后重试"));
        }
        let saved_at = Utc::now();
        sub.draft_answers_json = items_to_json(&input.items)?;
        sub.draft_saved_at = Some(saved_at);
        sub.draft_version += 1;
        if !self.subs.save_draft(&sub, input.expected_version).await? {
            return Err(DomainError::conflict("草稿已在别处更新，请刷新后重试"));
        }
        Ok(ExamDraftSaved {
            version: sub.draft_version,
            saved_at,
        })
    }

    /// 到点未交卷的草稿自动判分；返回本轮处理成功的份数。
    pub async fn sweep_expired_drafts(&self, limit: u32) -> DomainResult<usize> {
        let subs = self.subs.list_expired_drafts(Utc::now(), limit).await?;
        let mut done = 0usize;
        for sub in subs {
            let Some(e) = self.exams.find(&sub.exam_id).await? else {
                continue;
            };
            let sid = sub.id.clone();
            let items = match items_from_json(&sub.draft_answers_json) {
                Ok(v) => v,
                Err(err) => {
                    tracing::warn!("自动交卷跳过 {sid}：草稿解析失败 {err}");
                    continue;
                }
            };
            if items.is_empty() {
                continue;
            }
            match self.finalize(&e, sub, &items, true).await {
                Ok(_) => done += 1,
                Err(err) => tracing::warn!("自动交卷失败 {sid}：{err}"),
            }
        }
        Ok(done)
    }

    /// 把一份提交转为正式交卷；条件是 submitted_at 仍为空，避免人工交卷和巡检重复写。
    async fn finalize(
        &self,
        e: &Exam,
        mut sub: ExamSubmission,
        items: &[(String, String)],
        auto: bool,
    ) -> DomainResult<ExamSubmitResult> {
        let doc = crate::deck::validate_exam_doc(&e.doc_json)?;
        let questions: Vec<&crate::deck::DeckBlock> = doc
            .all_blocks()
            .into_iter()
            .filter(|b| b.is_question() && !b.teacher_only && !b.id.is_empty())
            .collect();
        let mut by_qid: HashMap<&str, &str> = HashMap::new();
        for (qid, value) in items {
            by_qid.insert(qid.as_str(), value.as_str());
        }
        let mut score = 0i32;
        let mut graded_items: Vec<(String, String)> = Vec::with_capacity(questions.len());
        // 逐题判分结果：所有题（含未作答）都写，供错题本与成绩分析。
        let mut question_results: Vec<ExamQuestionResult> = Vec::with_capacity(questions.len());
        // 考试错题：只收“实际作答且答错”的题；未作答不进错题本，避免整卷空白刷满。
        let mut wrong_rows: Vec<domain::wrong_question::NewWrongQuestion> = Vec::new();
        for block in &questions {
            let value = by_qid.get(block.id.as_str()).copied().unwrap_or("");
            graded_items.push((block.id.clone(), value.to_string()));
            let answered = !value.trim().is_empty();
            let correct = answered && grade_block(block, value);
            if correct {
                score += 1;
            }
            question_results.push(ExamQuestionResult {
                question_id: block.id.clone(),
                q_type: block.kind.clone(),
                answer: value.to_string(),
                correct,
            });
            if answered && !correct {
                wrong_rows.push(wrong_question_from_block(
                    &sub.student_key,
                    &sub.student_name,
                    &e.course_id,
                    SOURCE_EXAM,
                    &e.id,
                    block,
                    value,
                ));
            }
        }
        let now = Utc::now();
        let late = now > sub.ends_at(e.duration_min);
        sub.submitted_at = Some(now);
        sub.answers_json = items_to_json(&graded_items)?;
        sub.draft_answers_json = "[]".to_string();
        sub.draft_saved_at = None;
        sub.score = score;
        sub.total = questions.len() as i32;
        sub.late = late;
        sub.auto_submitted = auto;
        if self.subs.update_submit(&sub).await? {
            self.persist_after_submit(e, &sub, &question_results, &wrong_rows)
                .await;
            return Ok(result_from_sub(&sub));
        }
        // 已被另一个请求（人工交卷 / 巡检）抢先落库，返回那一份的正式结果。
        let current = self
            .subs
            .find(&sub.id)
            .await?
            .ok_or(DomainError::NotFound)?;
        Ok(result_from_sub(&current))
    }

    /// 交卷落库成功后的旁路写入：逐题结果 + 考试错题自动入错题本。
    /// 失败只记告警、不回滚已成功的交卷（否则学生看到“交卷失败”而实际已判分）。
    async fn persist_after_submit(
        &self,
        e: &Exam,
        sub: &ExamSubmission,
        results: &[ExamQuestionResult],
        wrong_rows: &[domain::wrong_question::NewWrongQuestion],
    ) {
        if let Err(err) = self
            .subs
            .replace_question_results(&sub.id, &e.id, &sub.student_key, results)
            .await
        {
            tracing::warn!("考试逐题结果写入失败 {}：{err}", sub.id);
        }
        if !wrong_rows.is_empty() {
            if let Err(err) = self.wrong_questions.upsert_auto(wrong_rows).await {
                tracing::warn!("考试错题自动入错题本失败 {}：{err}", sub.id);
            }
        }
        // 成绩台账：交卷判分后自动写入一行（source=online，source_ref=提交 id），
        // 让在线考试和线下导入进同一张 grade_ledger，排名/进退步只读这张表。
        match CourseId::new(&e.course_id) {
            Ok(cid) => match self.courses.find(&cid).await {
                Ok(Some(course)) => {
                    if let Err(err) = self.grades.record_online_exam(e, &course, sub).await {
                        tracing::warn!("在线考试成绩写入台账失败 {}：{err}", sub.id);
                    }
                }
                Ok(None) => tracing::warn!("在线考试成绩写入台账跳过 {}：课程不存在", sub.id),
                Err(err) => tracing::warn!("在线考试成绩写入台账跳过 {}：{err}", sub.id),
            },
            Err(err) => tracing::warn!("在线考试成绩写入台账跳过 {}：{err}", sub.id),
        }
    }

    /// 教师端全班考试 AI 分析上下文：仅聚合已交卷成绩与逐题正确/错误/未答数量，不含学生身份信息。
    pub async fn teacher_ai_context(
        &self,
        teacher: &TeacherAccount,
        exam_id: &str,
    ) -> DomainResult<ExamClassAiContext> {
        let e = self.owned_exam(teacher, exam_id).await?;
        let submitted: Vec<ExamSubmission> = self
            .subs
            .list_by_exam(exam_id)
            .await?
            .into_iter()
            .filter(|s| s.is_submitted())
            .collect();
        if submitted.is_empty() {
            return Err(DomainError::invalid("还没有学生交卷，暂时无法生成 AI 分析"));
        }
        let doc = crate::deck::validate_exam_doc(&e.doc_json)?;
        let blocks: Vec<&crate::deck::DeckBlock> = doc
            .all_blocks()
            .into_iter()
            .filter(|b| b.is_question() && !b.teacher_only && !b.id.is_empty())
            .collect();
        if blocks.is_empty() {
            return Err(DomainError::invalid("这场考试没有题目"));
        }
        let full_score = blocks.len() as i32;
        let student_count = submitted.len();
        let mut score_sum = 0i64;
        let mut highest = i32::MIN;
        let mut lowest = i32::MAX;
        let mut pass_count = 0usize;
        let mut score_bands = [0usize; 3];
        let mut parsed_answers: Vec<HashMap<String, String>> = Vec::with_capacity(student_count);
        for sub in &submitted {
            score_sum += i64::from(sub.score);
            highest = highest.max(sub.score);
            lowest = lowest.min(sub.score);
            let rate = if full_score > 0 {
                f64::from(sub.score) / f64::from(full_score)
            } else {
                0.0
            };
            if rate >= 0.6 {
                pass_count += 1;
            }
            if rate < 0.6 {
                score_bands[0] += 1;
            } else if rate < 0.8 {
                score_bands[1] += 1;
            } else {
                score_bands[2] += 1;
            }
            parsed_answers.push(items_from_json(&sub.answers_json)?.into_iter().collect());
        }
        let mut all_stats: Vec<ExamClassQuestionStat> = Vec::with_capacity(blocks.len());
        for (index, block) in blocks.iter().enumerate() {
            let mut correct_count = 0usize;
            let mut wrong_count = 0usize;
            let mut unanswered_count = 0usize;
            for answers in &parsed_answers {
                let raw = answers
                    .get(&block.id)
                    .map(String::as_str)
                    .unwrap_or_default();
                if raw.trim().is_empty() {
                    unanswered_count += 1;
                } else if grade_block(block, raw) {
                    correct_count += 1;
                } else {
                    wrong_count += 1;
                }
            }
            all_stats.push(ExamClassQuestionStat {
                number: index + 1,
                q_type: block.kind.clone(),
                stem: block.q.clone().unwrap_or_default(),
                correct_count,
                wrong_count,
                unanswered_count,
            });
        }
        let mut selected = all_stats.clone();
        selected.sort_by(|a, b| {
            let a_rate = a.correct_count as f64 / student_count.max(1) as f64;
            let b_rate = b.correct_count as f64 / student_count.max(1) as f64;
            a_rate
                .partial_cmp(&b_rate)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.number.cmp(&b.number))
        });
        selected.truncate(MAX_CLASS_AI_QUESTIONS);
        selected.sort_by_key(|q| q.number);
        let omitted = all_stats.len().saturating_sub(selected.len());
        Ok(ExamClassAiContext {
            title: e.title.clone(),
            student_count,
            total_questions: full_score as usize,
            full_score,
            average_score: score_sum as f64 / student_count as f64,
            highest_score: highest,
            lowest_score: lowest,
            pass_count,
            score_bands,
            questions: selected,
            omitted,
        })
    }

    /// 教师端单份提交的主观题 AI 评分建议上下文：只取该考试的问答（qa）题，不修改成绩。
    pub async fn subjective_ai_context(
        &self,
        teacher: &TeacherAccount,
        exam_id: &str,
        submission_id: &str,
    ) -> DomainResult<ExamSubjectiveAiContext> {
        let e = self.owned_exam(teacher, exam_id).await?;
        let sub = self
            .subs
            .find(submission_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if sub.exam_id != exam_id {
            return Err(DomainError::NotFound);
        }
        if !sub.is_submitted() {
            return Err(DomainError::invalid("这名学生还没有交卷"));
        }
        let doc = crate::deck::validate_exam_doc(&e.doc_json)?;
        let answers: HashMap<String, String> =
            items_from_json(&sub.answers_json)?.into_iter().collect();
        let mut items = Vec::new();
        let mut qa_total = 0usize;
        for (index, block) in doc
            .all_blocks()
            .into_iter()
            .filter(|b| b.is_question() && !b.teacher_only && !b.id.is_empty())
            .enumerate()
        {
            if block.kind != "qa" {
                continue;
            }
            qa_total += 1;
            if items.len() >= MAX_SUBJECTIVE_AI_ITEMS {
                continue;
            }
            let raw = answers
                .get(&block.id)
                .map(String::as_str)
                .unwrap_or_default();
            let answered = !raw.trim().is_empty();
            items.push(ExamSubjectiveItem {
                number: index + 1,
                stem: block.q.clone().unwrap_or_default(),
                reference_answer: block
                    .answer
                    .as_ref()
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                keywords: block.keywords.clone(),
                student_answer: raw.trim().to_string(),
                answered,
                rule_correct: answered && grade_block(block, raw),
            });
        }
        if qa_total == 0 {
            return Err(DomainError::invalid(
                "这场考试没有问答题，无需主观题评分建议",
            ));
        }
        let omitted = qa_total.saturating_sub(items.len());
        Ok(ExamSubjectiveAiContext {
            title: e.title.clone(),
            items,
            omitted,
        })
    }

    /// 学生本人已交卷考试的 AI 分析上下文：只校验并使用当前登录学生自己的提交。
    pub async fn ai_context_for_student(
        &self,
        actor: &TeacherAccount,
        course_id: &str,
        exam_id: &str,
    ) -> DomainResult<ExamAiContext> {
        if actor.role != Role::Student {
            return Err(DomainError::Forbidden);
        }
        let e = self
            .exams
            .find(exam_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if e.course_id != course_id {
            return Err(DomainError::NotFound);
        }
        let sub = self
            .subs
            .find_by_exam_student(exam_id, actor.id.as_str())
            .await?
            .ok_or_else(|| DomainError::invalid("还没有参加这场考试"))?;
        if !sub.is_submitted() {
            return Err(DomainError::invalid("请先交卷后再查看 AI 分析"));
        }
        let doc = crate::deck::validate_exam_doc(&e.doc_json)?;
        let blocks: Vec<&crate::deck::DeckBlock> = doc
            .all_blocks()
            .into_iter()
            .filter(|b| b.is_question() && !b.teacher_only && !b.id.is_empty())
            .collect();
        if blocks.is_empty() {
            return Err(DomainError::invalid("这场考试没有可分析的题目"));
        }
        let answers: HashMap<String, String> =
            items_from_json(&sub.answers_json)?.into_iter().collect();
        let mut all = Vec::with_capacity(blocks.len());
        let mut wrong_count = 0usize;
        let mut unanswered_count = 0usize;
        for (index, block) in blocks.iter().enumerate() {
            let raw = answers
                .get(&block.id)
                .map(String::as_str)
                .unwrap_or_default();
            let answered = !raw.trim().is_empty();
            let correct = answered && grade_block(block, raw);
            if !answered {
                unanswered_count += 1;
            } else if !correct {
                wrong_count += 1;
            }
            all.push(ExamAiQuestion {
                number: index + 1,
                q_type: block.kind.clone(),
                stem: block.q.clone().unwrap_or_default(),
                options: block.options.clone(),
                student_answer: display_student_answer(block, raw),
                correct_answer: crate::deck::readable_answer(
                    &block.kind,
                    &block.options,
                    block.answer.as_ref(),
                ),
                answered,
                correct,
            });
        }
        let total_questions = all.len();
        let mut selected: Vec<ExamAiQuestion> =
            all.iter().filter(|q| !q.correct).cloned().collect();
        let remaining = MAX_EXAM_AI_QUESTIONS.saturating_sub(selected.len());
        selected.extend(all.iter().filter(|q| q.correct).take(remaining).cloned());
        selected.sort_by_key(|q| q.number);
        let omitted = total_questions.saturating_sub(selected.len());
        Ok(ExamAiContext {
            title: e.title.clone(),
            score: sub.score,
            total: sub.total,
            wrong_count,
            unanswered_count,
            questions: selected,
            omitted,
        })
    }

    pub async fn my_result(
        &self,
        course_id: &str,
        exam_id: &str,
        student_key: &str,
        expect_name: Option<&str>,
    ) -> DomainResult<Option<ExamSubmission>> {
        let e = self
            .exams
            .find(exam_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if e.course_id != course_id {
            return Err(DomainError::NotFound);
        }
        let key = domain::deck::DeckAnswer::normalize_student_key(student_key);
        let sub = self.subs.find_by_exam_student(exam_id, &key).await?;
        // 匿名通道：姓名不符按“没有提交”处理，既防枚举也不暴露该学号是否考过
        if let (Some(expect), Some(s)) = (expect_name, sub.as_ref()) {
            if !domain::deck::name_matches(expect, &s.student_name) {
                return Ok(None);
            }
        }
        Ok(sub)
    }
}

/// 学生版题目：剥掉 answer / keywords / 教师专属块，只留题干与选项。
/// 分栏容器（cols）里的子块同样处理，避免答案藏在嵌套里漏给学生。
fn student_questions(doc_json: &str) -> DomainResult<String> {
    crate::deck::validate_exam_doc(doc_json)?;
    let mut v: Value = serde_json::from_str(doc_json)
        .map_err(|e| DomainError::invalid(format!("题目结构损坏：{e}")))?;
    fn strip(blocks: &mut Vec<Value>) {
        blocks.retain(|b| {
            !b.get("teacherOnly")
                .and_then(|t| t.as_bool())
                .unwrap_or(false)
        });
        for b in blocks.iter_mut() {
            if let Some(o) = b.as_object_mut() {
                o.remove("answer");
                o.remove("keywords");
            }
            if let Some(cols) = b.get_mut("cols").and_then(|c| c.as_array_mut()) {
                for col in cols.iter_mut() {
                    if let Some(arr) = col.as_array_mut() {
                        strip(arr);
                    }
                }
            }
        }
    }
    if let Some(blocks) = v.get_mut("blocks").and_then(|b| b.as_array_mut()) {
        strip(blocks);
    }
    if let Some(pages) = v.get_mut("pages").and_then(|p| p.as_array_mut()) {
        for p in pages.iter_mut() {
            if let Some(blocks) = p.get_mut("blocks").and_then(|b| b.as_array_mut()) {
                strip(blocks);
            }
        }
    }
    Ok(v.to_string())
}

/// 启发式切题： numbered 题干 / A. 选项 / 答案: 行 → DeckDoc JSON。
pub fn text_to_doc(text: &str) -> DomainResult<String> {
    struct Cur {
        stem: String,
        options: Vec<String>,
        answer: Option<String>,
    }
    let mut blocks: Vec<Value> = Vec::new();
    let mut cur: Option<Cur> = None;
    let flush = |cur: &mut Option<Cur>, blocks: &mut Vec<Value>| {
        if let Some(c) = cur.take() {
            if c.stem.trim().is_empty() {
                return;
            }
            let n = blocks.len() + 1;
            let letters = answer_letters(c.answer.as_deref().unwrap_or(""));
            let (kind, answer) = if c.options.len() >= 2 {
                if letters.len() > 1 {
                    let mut idx: Vec<u64> = letters.iter().map(|l| (l - b'A') as u64).collect();
                    idx.sort();
                    idx.dedup();
                    ("multi", json!(idx))
                } else {
                    let idx = letters.first().map(|l| (l - b'A') as u64).unwrap_or(0);
                    ("single", json!(idx))
                }
            } else if c.answer.is_some() {
                ("fill", json!(c.answer.clone().unwrap_or_default()))
            } else {
                ("qa", Value::Null)
            };
            blocks.push(json!({
                "id": format!("q{n}"),
                "type": kind,
                "q": c.stem.trim(),
                "options": c.options,
                "keywords": [],
                "answer": answer,
            }));
        }
    };
    for line in text.lines() {
        // 去掉 BOM / 零宽字符，避免 Word 导出的首行题号被粘住而漏题
        let line = line
            .trim()
            .trim_start_matches(['\u{feff}', '\u{200b}'])
            .trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = numbered_stem(line) {
            flush(&mut cur, &mut blocks);
            cur = Some(Cur {
                stem: rest.to_string(),
                options: Vec::new(),
                answer: None,
            });
        } else if let Some(opt) = option_text(line) {
            if let Some(c) = cur.as_mut() {
                c.options.push(opt.to_string());
            }
        } else if let Some(ans) = answer_text(line) {
            if let Some(c) = cur.as_mut() {
                c.answer = Some(ans.to_string());
            }
        } else if let Some(c) = cur.as_mut() {
            c.stem.push(' ');
            c.stem.push_str(line);
        }
    }
    flush(&mut cur, &mut blocks);
    if blocks.is_empty() {
        return Err(DomainError::invalid(
            "未识别到题目：请用「1. 题干 / A. 选项 / 答案: X」格式，或改用图片识别",
        ));
    }
    Ok(json!({ "pages": [{ "blocks": blocks }] }).to_string())
}

fn numbered_stem(line: &str) -> Option<&str> {
    let digits: String = line.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 3 {
        return None;
    }
    let rest = &line[digits.len()..];
    let sep = rest.chars().next()?;
    if !matches!(sep, '.' | '、' | '．' | ')' | '）' | ':' | '：') {
        return None;
    }
    let body = rest[sep.len_utf8()..].trim();
    if body.is_empty() {
        None
    } else {
        Some(body)
    }
}

fn option_text(line: &str) -> Option<&str> {
    let c = line.chars().next()?;
    if !('A'..='H').contains(&c) {
        return None;
    }
    let rest = &line[1..];
    let sep = rest.chars().next()?;
    if !matches!(sep, '.' | '、' | '．' | ')' | '）') {
        return None;
    }
    let body = rest[sep.len_utf8()..].trim();
    if body.is_empty() {
        None
    } else {
        Some(body)
    }
}

fn answer_text(line: &str) -> Option<&str> {
    for prefix in ["参考答案", "正确答案", "答案"] {
        if let Some(rest) = line.strip_prefix(prefix) {
            let rest = rest.trim_start_matches([':', '：']).trim();
            if !rest.is_empty() {
                return Some(rest);
            }
        }
    }
    None
}

fn answer_letters(raw: &str) -> Vec<u8> {
    raw.chars()
        .filter(|c| c.is_ascii_uppercase() && ('A'..='H').contains(c))
        .map(|c| c as u8)
        .collect()
}

/// 多模态模型返回的题目 JSON → DeckDoc JSON（容忍 markdown 代码块包裹）。
fn vision_to_doc(raw: &str) -> DomainResult<String> {
    let cleaned = raw.trim();
    let start = cleaned.find('[');
    let end = cleaned.rfind(']');
    let (Some(s), Some(e)) = (start, end) else {
        return Err(DomainError::invalid("AI 未返回可解析的题目 JSON"));
    };
    if e <= s {
        return Err(DomainError::invalid("AI 未返回可解析的题目 JSON"));
    }
    let arr: Vec<Value> = serde_json::from_str(&cleaned[s..=e])
        .map_err(|_| DomainError::invalid("AI 返回的题目 JSON 格式不正确"))?;
    let mut blocks = Vec::new();
    for (i, item) in arr.iter().enumerate() {
        let kind = item.get("type").and_then(|t| t.as_str()).unwrap_or("qa");
        if !matches!(kind, "single" | "multi" | "fill" | "qa") {
            continue;
        }
        let q = item.get("q").and_then(|t| t.as_str()).unwrap_or("").trim();
        if q.is_empty() {
            continue;
        }
        let options: Vec<String> = item
            .get("options")
            .and_then(|o| o.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let keywords: Vec<String> = item
            .get("keywords")
            .and_then(|o| o.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        blocks.push(json!({
            "id": format!("q{}", i + 1),
            "type": kind,
            "q": q,
            "options": options,
            "keywords": keywords,
            "answer": item.get("answer").cloned().unwrap_or(Value::Null),
        }));
    }
    if blocks.is_empty() {
        return Err(DomainError::invalid("AI 没有从图片中识别出有效题目"));
    }
    Ok(json!({ "pages": [{ "blocks": blocks }] }).to_string())
}
