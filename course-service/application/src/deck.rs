use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 轻量进程内 TTL 缓存，带同键 single-flight；看板允许秒级延迟。
struct TtlCache<K, V> {
    inner: Mutex<HashMap<K, (V, Instant)>>,
    inflight: Mutex<HashMap<K, Arc<tokio::sync::Mutex<()>>>>,
    ttl: Duration,
    capacity: usize,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl<K, V> TtlCache<K, V>
where
    K: Eq + std::hash::Hash + Clone,
    V: Clone,
{
    fn new(ttl: Duration, capacity: usize) -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            inflight: Mutex::new(HashMap::new()),
            ttl,
            capacity,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        }
    }

    fn get(&self, key: &K) -> Option<V> {
        let map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(key) {
            Some((value, expires)) if *expires > Instant::now() => {
                self.hits.fetch_add(1, Ordering::Relaxed);
                Some(value.clone())
            }
            _ => {
                self.misses.fetch_add(1, Ordering::Relaxed);
                None
            }
        }
    }

    fn insert(&self, key: K, value: V) {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (_, expires)| *expires > now);
        if map.len() >= self.capacity && !map.contains_key(&key) {
            if let Some(oldest) = map
                .iter()
                .min_by_key(|(_, (_, expires))| *expires)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest);
            }
        }
        map.insert(key, (value, now + self.ttl));
    }

    fn remove_with_prefix(&self, prefix: &str)
    where
        K: AsRef<str>,
    {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|k, _| !k.as_ref().starts_with(prefix));
    }

    fn lock_for(&self, key: &K) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > self.capacity * 2 {
            map.retain(|_, lock| Arc::strong_count(lock) > 1);
        }
        map.entry(key.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    async fn get_or_load<F, Fut, E>(&self, key: K, load: F) -> Result<V, E>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>>,
    {
        if let Some(value) = self.get(&key) {
            return Ok(value);
        }
        let lock = self.lock_for(&key);
        let _guard = lock.lock().await;
        if let Some(value) = self.get(&key) {
            return Ok(value);
        }
        load().await
    }
}

use chrono::{DateTime, Utc};
use domain::course::CourseId;
use domain::deck::{
    growth_trend, name_matches, rank_trend, DeckAnswer, DeckAnswerAggregate, RosterStudent,
};
use domain::error::{DomainError, DomainResult};
use domain::lesson::Material;
use domain::repository::{
    CourseRepository, DeckAnswerRepository, LessonRepository, MaterialRepository, RosterRepository,
    WrongQuestionRepository,
};
use domain::user::TeacherAccount;
use domain::wrong_question::{NewWrongQuestion, SOURCE_DECK};
use serde::Deserialize;
use serde_json::Value;

/// 课堂课件（可视化页面课件）的作答与统计用例。
pub struct DeckService {
    courses: Arc<dyn CourseRepository>,
    materials: Arc<dyn MaterialRepository>,
    answers: Arc<dyn DeckAnswerRepository>,
    roster: Arc<dyn RosterRepository>,
    lessons: Arc<dyn LessonRepository>,
    wrong_questions: Arc<dyn WrongQuestionRepository>,
    board_cache: TtlCache<String, Arc<LessonBoard>>,
    board_generation: Arc<AtomicU64>,
}

/// 学生自己的一条历史作答（复习时回显，只回传自己填过的内容）
#[derive(Debug, Clone)]
pub struct MyAnswer {
    pub question_id: String,
    pub answer: String,
    pub correct: bool,
}

pub struct StudentInfo {
    pub key: String,
    pub name: String,
    /// 请求是否来自已验证的学生登录态；匿名自报学号姓名不享有实名回收权限。
    pub authenticated: bool,
}

pub struct SubmitItem {
    pub question_id: String,
    pub value: String,
}

/// 单题判定结果：只回传对错，不回传标准答案，避免学生端直接拿到答案
#[derive(Debug, Clone)]
pub struct CheckResult {
    pub question_id: String,
    pub correct: bool,
}

pub struct SubmitOutcome {
    pub accepted: usize,
    pub results: Vec<CheckResult>,
}

#[derive(Debug, Clone)]
pub struct QuestionStat {
    pub question_id: String,
    pub q_type: String,
    pub question: String,
    pub total: i64,
    pub correct: i64,
}

#[derive(Debug, Clone)]
pub struct StudentItem {
    pub question_id: String,
    pub answer: String,
    pub correct: bool,
}

#[derive(Debug, Clone)]
pub struct StudentStat {
    pub student_key: String,
    pub student_name: String,
    pub items: Vec<StudentItem>,
    pub updated_at: Option<DateTime<Utc>>,
}

pub struct DeckStats {
    pub material_id: String,
    pub course_id: String,
    pub title: String,
    pub questions: Vec<QuestionStat>,
    pub students: Vec<StudentStat>,
}

/// 课堂看板：一节课（一个课时）里所有课堂课件的作答汇总，用来画完成度/正确率图表
#[derive(Debug, Clone)]
pub struct BoardStudent {
    pub student_key: String,
    pub student_name: String,
    /// 这节课的题目总数（各课件题数之和）
    pub total: i64,
    /// 已答题数（同一课件的同一题只算一次）
    pub answered: i64,
    /// 答对题数
    pub correct: i64,
}

#[derive(Debug, Clone)]
pub struct BoardMaterial {
    pub id: String,
    pub title: String,
    pub question_count: i64,
    /// 逐题正确率（看板展开明细用）
    pub questions: Vec<QuestionStat>,
    pub students: i64,
}

#[derive(Debug, Clone)]
pub struct LessonBoard {
    pub course_id: String,
    pub lesson_id: Option<String>,
    pub materials: Vec<BoardMaterial>,
    pub students: Vec<BoardStudent>,
    pub total_questions: i64,
    pub answered_slots: i64,
    pub correct_slots: i64,
    /// 教师维护的名单人数（0 表示还没导入名单）
    pub roster_total: i64,
    /// 名单里一次都没提交的学生——“谁还没交/谁没来”
    pub missing: Vec<RosterStudent>,
}

#[derive(Debug, Deserialize)]
pub struct DeckDoc {
    /// v1：所有区块平铺
    #[serde(default)]
    pub blocks: Vec<DeckBlock>,
    /// v2：按页组织（教师端多页编辑器保存的就是这个结构）
    #[serde(default)]
    pub pages: Vec<DeckPage>,
}

#[derive(Debug, Deserialize)]
pub struct DeckPage {
    #[serde(default)]
    pub blocks: Vec<DeckBlock>,
}

impl DeckDoc {
    /// 把 v1 的顶层 blocks 与 v2 的各页 blocks 摊平成一份（含分栏 cols 子块），
    /// 按 id 去重（同一题不该被算两次）。
    pub fn all_blocks(&self) -> Vec<&DeckBlock> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        fn walk<'a>(
            b: &'a DeckBlock,
            seen: &mut std::collections::HashSet<&'a str>,
            out: &mut Vec<&'a DeckBlock>,
        ) {
            if !b.id.is_empty() && !seen.insert(b.id.as_str()) {
                return;
            }
            out.push(b);
            for col in &b.cols {
                for cb in col {
                    walk(cb, seen, out);
                }
            }
        }
        for b in self
            .blocks
            .iter()
            .chain(self.pages.iter().flat_map(|p| p.blocks.iter()))
        {
            walk(b, &mut seen, &mut out);
        }
        out
    }
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct DeckBlock {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub q: Option<String>,
    /// 单选/多选的选项文字（填空为空）
    #[serde(default)]
    pub options: Vec<String>,
    /// 问答题的评分关键词（命中全部算对；留空=开放题，提交即计分）
    #[serde(default)]
    pub keywords: Vec<String>,
    /// 单选/多选的正确答案下标；填空是字符串答案（可用 | 或换行分隔多个可接受写法）
    #[serde(default)]
    pub answer: Option<Value>,
    #[serde(default, rename = "teacherOnly")]
    pub teacher_only: bool,
    /// 分栏容器（type = columns）：每列一组子块，判分/统计时摊平参与
    #[serde(default)]
    pub cols: Vec<Vec<DeckBlock>>,
}

impl DeckBlock {
    pub fn is_question(&self) -> bool {
        matches!(self.kind.as_str(), "single" | "multi" | "fill" | "qa")
    }
}

/// 解析可视化结构 JSON（课件 / 考试共用）。
pub fn parse_deck_json(raw: &str) -> DomainResult<DeckDoc> {
    serde_json::from_str::<DeckDoc>(raw)
        .map_err(|e| DomainError::invalid(format!("题目结构损坏：{e}")))
}

/// 校验考试题的可安全渲染结构：题号稳定且不含属性分隔符，题型必须在闭集合内。
/// 已存考试在开考时也会走同一校验；旧数据若不合法，明确拒绝而不是带着注入下发。
pub fn validate_exam_doc(raw: &str) -> DomainResult<DeckDoc> {
    let doc = parse_deck_json(raw)?;
    let mut seen = std::collections::HashSet::new();
    // 不能用 all_blocks：它会按 id 先去重，从而隐藏原始文档里的重复题号。
    // 这里逐层遍历原始树，重复题号必须在去重/下发前被明确拒绝。
    fn validate_blocks(
        blocks: &[DeckBlock],
        seen: &mut std::collections::HashSet<String>,
    ) -> DomainResult<()> {
        for block in blocks {
            if block.is_question() {
                let id = block.id.trim();
                if id.is_empty()
                    || id.len() > 64
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return Err(DomainError::invalid(
                        "考试题号只能包含字母、数字、- 和 _，长度 1~64",
                    ));
                }
                if !seen.insert(id.to_string()) {
                    return Err(DomainError::invalid(format!("考试题号重复：{id}")));
                }
                if !matches!(block.kind.as_str(), "single" | "multi" | "fill" | "qa") {
                    return Err(DomainError::invalid("考试题型无效"));
                }
            }
            for col in &block.cols {
                validate_blocks(col, seen)?;
            }
        }
        Ok(())
    }
    validate_blocks(&doc.blocks, &mut seen)?;
    for page in &doc.pages {
        validate_blocks(&page.blocks, &mut seen)?;
    }
    Ok(doc)
}

/// 判分入口（课件 / 考试共用）：归一化作答后比对标准答案。
pub fn grade_block(block: &DeckBlock, raw_value: &str) -> bool {
    let normalized = normalize_value(block.kind.as_str(), raw_value);
    is_correct(block, block.kind.as_str(), &normalized)
}

impl DeckService {
    pub fn new(
        courses: Arc<dyn CourseRepository>,
        materials: Arc<dyn MaterialRepository>,
        answers: Arc<dyn DeckAnswerRepository>,
        roster: Arc<dyn RosterRepository>,
        lessons: Arc<dyn LessonRepository>,
        wrong_questions: Arc<dyn WrongQuestionRepository>,
    ) -> Self {
        Self {
            courses,
            materials,
            answers,
            roster,
            lessons,
            wrong_questions,
            board_cache: TtlCache::new(Duration::from_secs(5), 512),
            board_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    /// 学生提交后按课程失效教师看板；同一课程的教师看板短期合并回源。
    pub fn invalidate_board_cache(&self, course_id: &str) {
        self.board_cache.remove_with_prefix(course_id);
        self.board_generation.fetch_add(1, Ordering::SeqCst);
    }

    /// 学生回显：取自己在这份课件上的历史作答（只给本人的，不泄露他人）
    pub async fn my_answers(
        &self,
        course_id: &str,
        material_id: &str,
        student_key: &str,
        expect_name: Option<&str>,
    ) -> DomainResult<Vec<MyAnswer>> {
        let cid = CourseId::new(course_id)?;
        let material = self
            .materials
            .find(material_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if material.course_id != cid || !material.visible {
            return Err(DomainError::NotFound);
        }
        // 课程下架后整门课学生端都打不开，回显也不能例外
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        let key = DeckAnswer::normalize_student_key(student_key);
        if key.is_empty() || key.chars().count() > DeckAnswer::MAX_STUDENT_KEY {
            return Ok(Vec::new());
        }
        let rows = self
            .answers
            .list_by_material_student(material_id, &key)
            .await?;
        // 匿名通道只凭学号不够：必须与提交时记录的姓名一致，防止枚举学号读走别人的作答
        if let Some(expect) = expect_name {
            if !rows.is_empty() && !rows.iter().all(|r| name_matches(expect, &r.student_name)) {
                return Err(DomainError::Forbidden);
            }
        }
        Ok(rows
            .into_iter()
            .map(|r| MyAnswer {
                question_id: r.question_id,
                answer: r.answer,
                correct: r.correct,
            })
            .collect())
    }

    /// AI 解题分析用：取某道题的题干 / 选项 / 可读标准答案（校验课件归属与可见性）。
    pub async fn question_brief(
        &self,
        course_id: &str,
        material_id: &str,
        qid: &str,
    ) -> DomainResult<QuestionBrief> {
        let cid = CourseId::new(course_id)?;
        let material = self
            .materials
            .find(material_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if material.course_id != cid || !material.visible {
            return Err(DomainError::NotFound);
        }
        // 课程下架后学生端整门课都打不开，取题面（含标准答案）也不能例外
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        let doc = parse_doc(&material)?;
        let block = doc
            .all_blocks()
            .into_iter()
            .find(|b| b.id == qid && b.is_question())
            .ok_or(DomainError::NotFound)?;
        let correct = readable_answer(&block.kind, &block.options, block.answer.as_ref());
        Ok(QuestionBrief {
            kind: block.kind.clone(),
            question: block.q.clone().unwrap_or_default(),
            options: block.options.clone(),
            correct_answer: correct,
        })
    }

    /// 教师本人课程下的可见课件题目；AI 出题只能读取这些题目作为素材。
    pub async fn question_material_for_teacher(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        material_id: &str,
    ) -> DomainResult<Vec<DeckBlock>> {
        let cid = self.owned(teacher, course_id).await?;
        let material = self
            .materials
            .find(material_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if material.course_id != cid || !material.visible {
            return Err(DomainError::NotFound);
        }
        Ok(parse_doc(&material)?
            .all_blocks()
            .into_iter()
            .filter(|b| b.is_question())
            .cloned()
            .collect())
    }

    /// 教师读取名单
    pub async fn roster(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<Vec<RosterStudent>> {
        let cid = self.owned(teacher, course_id).await?;
        self.roster.list(&cid).await
    }

    /// 教师读取名单明细：返回 (学生, 来源)，来源为关联教学班自动汇总（class_member）
    /// 或课程例外名单（exception）。接口层不直接访问仓储，统一经此用例。
    /// 与 `CourseService::teacher_detail` 同口径：课程所有者本人或平台管理员可读。
    pub async fn roster_entries(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<Vec<(RosterStudent, String)>> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) && !matches!(teacher.role, domain::user::Role::Admin) {
            return Err(DomainError::Forbidden);
        }
        self.roster.entries(&cid).await
    }

    /// 教师替换课程例外名单（粘贴一段文本，服务端解析去重）。
    /// 关联班级成员由 class_member 自动汇总，不写入 course_student。
    pub async fn save_roster(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        raw: &str,
    ) -> DomainResult<Vec<RosterStudent>> {
        let cid = self.owned(teacher, course_id).await?;
        let list = RosterStudent::parse_list(raw);
        self.roster.replace(&cid, &list).await?;
        Ok(list)
    }

    async fn owned(&self, teacher: &TeacherAccount, course_id: &str) -> DomainResult<CourseId> {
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

    fn can_reclaim_anonymous_answer(
        student: &StudentInfo,
        name_conflict: bool,
        roster_name: Option<&str>,
    ) -> bool {
        student.authenticated
            && name_conflict
            && roster_name
                .map(|rn| name_matches(&student.name, rn))
                .unwrap_or(false)
    }

    /// 学生提交：逐题判定并落库；普通首答原子写入且不覆盖，只有已认证名册学生可回收匿名占位。
    pub async fn submit(
        &self,
        course_id: &str,
        material_id: &str,
        student: StudentInfo,
        items: Vec<SubmitItem>,
    ) -> DomainResult<SubmitOutcome> {
        let course_id = CourseId::new(course_id)?;
        let material = self
            .materials
            .find(material_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        // 上传的单文件互动课件也可携带平台题目结构；是否可作答由 editor_json 决定，
        // 不再仅凭 kind=page 拒绝。历史作答接口同样沿用这一判定。
        if material.course_id != course_id || !material.visible {
            return Err(DomainError::NotFound);
        }
        let course = self
            .courses
            .find(&course_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        let doc = parse_doc(&material)?;
        let questions: Vec<&DeckBlock> = doc
            .all_blocks()
            .into_iter()
            .filter(|b| b.is_question() && !b.teacher_only && !b.id.is_empty())
            .collect();
        if questions.is_empty() {
            return Err(DomainError::invalid("这份课件里没有可以作答的题目"));
        }

        let key = DeckAnswer::normalize_student_key(&student.key);
        if key.is_empty() || key.chars().count() > DeckAnswer::MAX_STUDENT_KEY {
            return Err(DomainError::invalid("请填写 1~64 个字符的学号或姓名"));
        }
        let name = student.name.trim().to_string();
        if name.is_empty() || name.chars().count() > DeckAnswer::MAX_STUDENT_NAME {
            return Err(DomainError::invalid("请填写 1~60 个字符的姓名"));
        }
        // 名册姓名校验：匿名通道和已登录通道都不得用任意姓名写入。
        // 未入册或名册姓名为空直接拒绝，避免匿名抢注。
        crate::identity::assert_roster_name(self.roster.as_ref(), course_id.as_str(), &key, &name)
            .await?;
        let roster_name = self
            .roster
            .list(&course_id)
            .await?
            .into_iter()
            .find(|s| s.key.trim().to_lowercase() == key)
            .map(|s| s.name.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(rn) = &roster_name {
            if !name_matches(&name, rn) {
                return Err(DomainError::Forbidden);
            }
        }
        if items.len() > 100 {
            return Err(DomainError::invalid("一次提交的题目过多"));
        }

        // 防冒名写：这个学号已经作答过，姓名必须与历史记录一致。
        // 匿名首写仍然允许（未注册旁听），但一旦占了位，后来者不能改掉别人的姓名和答案。
        let existing = self
            .answers
            .list_by_material_student(&material.id, &key)
            .await?;
        let name_conflict = !existing.is_empty()
            && !existing
                .iter()
                .all(|r| name_matches(&name, &r.student_name));
        // 仅名册匹配不足以证明身份：必须来自有效学生登录态，匿名请求仅凭自报学号姓名不得覆盖他人占位。
        let squat_reclaim =
            Self::can_reclaim_anonymous_answer(&student, name_conflict, roster_name.as_deref());
        if name_conflict && !squat_reclaim {
            return Err(DomainError::Forbidden);
        }
        let locked_existing: &[DeckAnswer] = if squat_reclaim { &[] } else { &existing };
        // 首答锁定：已作答的题不再重判/覆盖，只回首次结果，杜绝重试爆破答案（答案 oracle）
        let locked_map: std::collections::HashMap<&str, bool> = locked_existing
            .iter()
            .map(|r| (r.question_id.as_str(), r.correct))
            .collect();

        let mut rows = Vec::with_capacity(items.len());
        let mut results = Vec::with_capacity(items.len());
        // 判错的题（学生实际作答且答错）同步进错题本：来源为课件，按 (学号, 课件, 题号) 幂等。
        let mut wrong_rows: Vec<NewWrongQuestion> = Vec::new();
        for item in items {
            let Some(block) = questions.iter().find(|b| b.id == item.question_id) else {
                // 忽略课件里不存在的题号，不让前端塞题
                continue;
            };
            // 首答锁定：已作答的题直接回首次对错，不重判、不覆盖（防重试爆破）
            if let Some(&prev_correct) = locked_map.get(block.id.as_str()) {
                results.push(CheckResult {
                    question_id: block.id.clone(),
                    correct: prev_correct,
                });
                continue;
            }
            let value = item.value.trim().to_string();
            if value.chars().count() > DeckAnswer::MAX_ANSWER_CHARS {
                return Err(DomainError::invalid("作答内容过长"));
            }
            if value.is_empty() {
                continue;
            }
            let normalized = normalize_value(block.kind.as_str(), &value);
            let correct = is_correct(block, block.kind.as_str(), &normalized);
            results.push(CheckResult {
                question_id: block.id.clone(),
                correct,
            });
            if !correct {
                wrong_rows.push(wrong_question_from_block(
                    &key,
                    &name,
                    material.course_id.as_str(),
                    SOURCE_DECK,
                    &material.id,
                    block,
                    &normalized,
                ));
            }
            rows.push(DeckAnswer {
                material_id: material.id.clone(),
                course_id: material.course_id.to_string(),
                student_key: key.clone(),
                student_name: name.clone(),
                question_id: block.id.clone(),
                q_type: block.kind.clone(),
                answer: normalized,
                correct,
                updated_at: None,
            });
        }
        if results.is_empty() {
            return Err(DomainError::invalid("没有收到有效作答"));
        }
        if squat_reclaim {
            // 名册真实学生可覆盖匿名占位；该分支必须使用更新写入。
            self.answers.upsert(&rows).await?;
        } else {
            // 普通首答只允许原子插入，不能让并发重试覆盖先落库答案。
            self.answers.insert_if_absent(&rows).await?;
            // 唯一键可能由另一个并发请求先占位；读回权威记录，避免返回与数据库不一致的判分，
            // 并在竞态下再次确认该学号所绑定姓名。
            let persisted = self
                .answers
                .list_by_material_student(&material.id, &key)
                .await?;
            if !persisted.is_empty()
                && !persisted
                    .iter()
                    .all(|answer| name_matches(&name, &answer.student_name))
            {
                return Err(DomainError::Forbidden);
            }
            let persisted_correct: std::collections::HashMap<&str, bool> = persisted
                .iter()
                .map(|answer| (answer.question_id.as_str(), answer.correct))
                .collect();
            for result in &mut results {
                if let Some(correct) = persisted_correct.get(result.question_id.as_str()) {
                    result.correct = *correct;
                }
            }
        }
        self.invalidate_board_cache(course_id.as_str());
        // 判错的题自动进错题本；失败只记告警，不回滚已落库的作答（学生已看到判分结果）。
        if !wrong_rows.is_empty() {
            if let Err(err) = self.wrong_questions.upsert_auto(&wrong_rows).await {
                tracing::warn!("课件错题自动入错题本失败 material={}：{err}", material.id);
            }
        }
        Ok(SubmitOutcome {
            accepted: rows.len(),
            results,
        })
    }

    /// 教师端统计：每题的作答人数/正确人数 + 每个学生的逐题作答
    pub async fn stats(
        &self,
        teacher: &TeacherAccount,
        material_id: &str,
    ) -> DomainResult<DeckStats> {
        let material = self
            .materials
            .find(material_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let course = self
            .courses
            .find(&material.course_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        let doc = parse_doc(&material)?;
        let questions: Vec<(String, String, String)> = doc
            .all_blocks()
            .into_iter()
            .filter(|b| b.is_question() && !b.teacher_only && !b.id.is_empty())
            .map(|b| {
                (
                    b.id.clone(),
                    b.kind.clone(),
                    b.q.clone().unwrap_or_default(),
                )
            })
            .collect();

        let rows = self.answers.list_by_material(&material.id).await?;
        let mut stats: Vec<QuestionStat> = questions
            .iter()
            .map(|(qid, qtype, qtext)| QuestionStat {
                question_id: qid.clone(),
                q_type: qtype.clone(),
                question: qtext.clone(),
                total: 0,
                correct: 0,
            })
            .collect();

        let mut students: Vec<StudentStat> = Vec::new();
        for row in rows {
            if let Some(s) = stats.iter_mut().find(|s| s.question_id == row.question_id) {
                s.total += 1;
                if row.correct {
                    s.correct += 1;
                }
            }
            let idx = match students
                .iter()
                .position(|s| s.student_key == row.student_key)
            {
                Some(i) => i,
                None => {
                    students.push(StudentStat {
                        student_key: row.student_key.clone(),
                        student_name: row.student_name.clone(),
                        items: Vec::new(),
                        updated_at: row.updated_at,
                    });
                    students.len() - 1
                }
            };
            let entry = &mut students[idx];
            if row.updated_at > entry.updated_at || entry.updated_at.is_none() {
                entry.updated_at = row.updated_at;
                entry.student_name = row.student_name.clone();
            }
            entry.items.push(StudentItem {
                question_id: row.question_id,
                answer: row.answer,
                correct: row.correct,
            });
        }

        Ok(DeckStats {
            material_id: material.id.clone(),
            course_id: material.course_id.to_string(),
            title: material.title.clone(),
            questions: stats,
            students,
        })
    }

    /// 一节课的看板：把该课时下所有课堂课件的作答汇总成按学生的完成度/正确率
    pub async fn board(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        lesson_id: Option<&str>,
    ) -> DomainResult<LessonBoard> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        let all = self.materials.list_by_course(&cid, false).await?;
        let picked: Vec<Material> = all
            .into_iter()
            .filter(|m| m.editor_json.is_some())
            .filter(|m| match lesson_id {
                Some(l) => m.lesson_id.as_deref() == Some(l),
                None => true,
            })
            .collect();

        let cache_key = format!("{course_id}|{}", lesson_id.unwrap_or("*"));
        let generation = self.board_generation.load(Ordering::SeqCst);
        if let Some(cached) = self.board_cache.get(&cache_key) {
            return Ok(cached.as_ref().clone());
        }
        let course_id_owned = course_id.to_string();
        let lesson_id_owned = lesson_id.map(|s| s.to_string());
        let picked_owned = picked.clone();
        let board = self
            .board_cache
            .get_or_load(cache_key.clone(), || async move {
                let mut mats: Vec<BoardMaterial> = Vec::new();
                let mut students: Vec<BoardStudent> = Vec::new();
                let mut total_questions: i64 = 0;
                let mut answered_slots: i64 = 0;
                let mut correct_slots: i64 = 0;

                // 一次 IN 取回所有课件的聚合行，按课件分组，不拉答案正文。
                let ids: Vec<String> = picked_owned.iter().map(|m| m.id.clone()).collect();
                let mut by_mat: std::collections::HashMap<String, Vec<DeckAnswerAggregate>> =
                    std::collections::HashMap::new();
                for row in self.answers.list_stats_by_materials(&ids).await? {
                    by_mat.entry(row.material_id.clone()).or_default().push(row);
                }

                for m in &picked_owned {
                    // 结构坏掉的课件跳过，不让一份坏数据拖垮整个看板
                    let Ok(doc) = parse_doc(m) else { continue };
                    let qids: Vec<String> = doc
                        .all_blocks()
                        .into_iter()
                        .filter(|b| b.is_question() && !b.teacher_only && !b.id.is_empty())
                        .map(|b| b.id.clone())
                        .collect();
                    if qids.is_empty() {
                        continue;
                    }
                    total_questions += qids.len() as i64;
                    let mut per_q: Vec<QuestionStat> = doc
                        .all_blocks()
                        .into_iter()
                        .filter(|b| b.is_question() && !b.teacher_only && !b.id.is_empty())
                        .map(|b| QuestionStat {
                            question_id: b.id.clone(),
                            q_type: b.kind.clone(),
                            question: b.q.clone().unwrap_or_default(),
                            total: 0,
                            correct: 0,
                        })
                        .collect();
                    let rows = by_mat.remove(&m.id).unwrap_or_default();
                    let mut mat_students = std::collections::HashSet::new();
                    for row in rows {
                        if !qids.iter().any(|q| q == &row.question_id) {
                            continue;
                        }
                        if let Some(q) = per_q.iter_mut().find(|q| q.question_id == row.question_id)
                        {
                            q.total += row.total;
                            q.correct += row.correct;
                        }
                        mat_students.insert(row.student_key.clone());
                        let idx = match students
                            .iter()
                            .position(|s| s.student_key == row.student_key)
                        {
                            Some(i) => i,
                            None => {
                                students.push(BoardStudent {
                                    student_key: row.student_key.clone(),
                                    student_name: row.student_name.clone(),
                                    total: 0,
                                    answered: 0,
                                    correct: 0,
                                });
                                students.len() - 1
                            }
                        };
                        let s = &mut students[idx];
                        s.student_name = row.student_name.clone();
                        s.answered += row.total;
                        answered_slots += row.total;
                        s.correct += row.correct;
                        correct_slots += row.correct;
                    }
                    mats.push(BoardMaterial {
                        id: m.id.clone(),
                        title: m.title.clone(),
                        question_count: qids.len() as i64,
                        questions: per_q,
                        students: mat_students.len() as i64,
                    });
                }

                for s in students.iter_mut() {
                    s.total = total_questions;
                }
                // 名单里的人如果一题都没交，也要出现在“未提交”里（这才是考勤价值）
                let roster = self.roster.list(&cid).await.unwrap_or_default();
                let submitted: std::collections::HashSet<&str> =
                    students.iter().map(|s| s.student_key.as_str()).collect();
                let missing: Vec<RosterStudent> = roster
                    .iter()
                    .filter(|r| !submitted.contains(r.key.as_str()))
                    .cloned()
                    .collect();
                // 完成度高的排前面，方便老师一眼看到谁还没交
                students.sort_by(|a, b| {
                    let ra = if a.total > 0 {
                        a.answered * 100 / a.total
                    } else {
                        0
                    };
                    let rb = if b.total > 0 {
                        b.answered * 100 / b.total
                    } else {
                        0
                    };
                    rb.cmp(&ra).then(a.student_name.cmp(&b.student_name))
                });

                Ok::<_, DomainError>(Arc::new(LessonBoard {
                    course_id: course_id_owned,
                    lesson_id: lesson_id_owned,
                    materials: mats,
                    students,
                    total_questions,
                    answered_slots,
                    correct_slots,
                    roster_total: roster.len() as i64,
                    missing,
                }))
            })
            .await?;
        // 回源期间若有新作答/课件变更，旧结果不能重新填入缓存。
        if generation == self.board_generation.load(Ordering::SeqCst)
            && self.board_cache.get(&cache_key).is_none()
        {
            self.board_cache.insert(cache_key, board.clone());
        }
        Ok(board.as_ref().clone())
    }

    /// 成长曲线：按课时/课件顺序，班级平均正确率一条线，每个学生一条线。
    /// 进退步 = 后半段平均正确率 − 前半段平均正确率（各取有作答的点）。
    pub async fn growth(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<GrowthView> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        let (points, stu_series, roster_total) = self.collect_series(&cid, false).await?;

        let class_rates: Vec<Option<f64>> = points
            .iter()
            .map(|p| {
                if p.answered > 0 {
                    Some(p.correct as f64 * 100.0 / p.answered as f64)
                } else {
                    None
                }
            })
            .collect();

        let mut students: Vec<GrowthStudent> = stu_series
            .into_iter()
            .map(|(key, (name, series))| {
                let rates: Vec<Option<f64>> = series
                    .iter()
                    .map(|s| {
                        s.map(|(a, c)| {
                            if a > 0 {
                                c as f64 * 100.0 / a as f64
                            } else {
                                0.0
                            }
                        })
                    })
                    .collect();
                let answered: i64 = series.iter().filter_map(|s| *s).map(|(a, _)| a).sum();
                let correct: i64 = series.iter().filter_map(|s| *s).map(|(_, c)| c).sum();
                let trend = growth_trend(&rates);
                GrowthStudent {
                    key,
                    name,
                    answered,
                    correct,
                    rates,
                    trend,
                }
            })
            .collect();
        students.sort_by(|a, b| a.name.cmp(&b.name).then(a.key.cmp(&b.key)));

        Ok(GrowthView {
            course_id: cid.to_string(),
            points,
            class_rates,
            students,
            roster_total: roster_total as i64,
        })
    }

    /// 共享采集：课时顺序横轴 + 每个学生每份课件的 (answered, correct) 序列。
    /// 教师成长曲线与学生排名进退步都用这一份数据，口径一致。
    async fn collect_series(
        &self,
        cid: &CourseId,
        only_visible: bool,
    ) -> DomainResult<(
        Vec<GrowthPoint>,
        std::collections::HashMap<String, (String, Vec<Option<(i64, i64)>>)>,
        usize,
    )> {
        // 课时顺序决定横轴：课时 sort_no → 课件 sort_no；没挂课时的排最后
        let lessons = self.lessons.list_by_course(cid, only_visible).await?;
        let lesson_order: std::collections::HashMap<String, (i32, String)> = lessons
            .iter()
            .map(|l| (l.id.clone(), (l.sort_no, l.title.clone())))
            .collect();
        let mut picked: Vec<Material> = self
            .materials
            .list_by_course(cid, only_visible)
            .await?
            .into_iter()
            .filter(|m| m.editor_json.is_some())
            .collect();
        picked.sort_by_key(|m| {
            let (ls, lt) = m
                .lesson_id
                .as_ref()
                .and_then(|id| lesson_order.get(id))
                .map(|(s, t)| (*s, t.clone()))
                .unwrap_or((i32::MAX, String::new()));
            (ls, lt, m.sort_no)
        });

        let mut points: Vec<GrowthPoint> = Vec::new();
        type Series = Vec<Option<(i64, i64)>>;
        let mut stu_series: std::collections::HashMap<String, (String, Series)> =
            std::collections::HashMap::new();

        // 与看板同口径：一次 IN 取回轻装行再按课件分组，不逐份查库、不拉 answer 正文
        let ids: Vec<String> = picked.iter().map(|m| m.id.clone()).collect();
        let mut by_mat: std::collections::HashMap<String, Vec<DeckAnswerAggregate>> =
            std::collections::HashMap::new();
        for row in self.answers.list_stats_by_materials(&ids).await? {
            by_mat.entry(row.material_id.clone()).or_default().push(row);
        }

        for m in &picked {
            let Ok(doc) = parse_doc(m) else { continue };
            let qids: Vec<String> = doc
                .all_blocks()
                .into_iter()
                .filter(|b| b.is_question() && !b.teacher_only && !b.id.is_empty())
                .map(|b| b.id.clone())
                .collect();
            if qids.is_empty() {
                continue;
            }
            let rows = by_mat.remove(&m.id).unwrap_or_default();
            let mut per_stu: std::collections::HashMap<String, (String, i64, i64)> =
                std::collections::HashMap::new();
            let mut answered = 0i64;
            let mut correct = 0i64;
            for row in rows {
                if !qids.iter().any(|q| q == &row.question_id) {
                    continue;
                }
                answered += row.total;
                correct += row.correct;
                let e = per_stu.entry(row.student_key.clone()).or_insert((
                    row.student_name.clone(),
                    0,
                    0,
                ));
                e.0 = row.student_name.clone();
                e.1 += row.total;
                e.2 += row.correct;
            }
            // 没人作答的课件不进曲线（免得一条长平线稀释趋势）
            if answered == 0 {
                continue;
            }
            let idx = points.len();
            let lesson_title = m
                .lesson_id
                .as_ref()
                .and_then(|id| lesson_order.get(id))
                .map(|(_, t)| t.clone())
                .unwrap_or_default();
            points.push(GrowthPoint {
                material_id: m.id.clone(),
                title: m.title.clone(),
                lesson_title,
                questions: qids.len() as i64,
                answered,
                correct,
                students: per_stu.len() as i64,
            });
            for (key, (name, a, c)) in per_stu {
                let entry = stu_series
                    .entry(key)
                    .or_insert_with(|| (name.clone(), vec![None; idx]));
                entry.0 = name;
                while entry.1.len() < idx {
                    entry.1.push(None);
                }
                entry.1.push(Some((a, c)));
            }
            // 已存在但这份没作答的学生补 None（曲线留缺口）
            for (_, series) in stu_series.values_mut() {
                while series.len() <= idx {
                    series.push(None);
                }
            }
        }

        let roster = self.roster.list(cid).await.unwrap_or_default();
        for r in &roster {
            stu_series
                .entry(r.key.clone())
                .or_insert_with(|| (r.name.clone(), vec![None; points.len()]));
        }
        Ok((points, stu_series, roster.len()))
    }

    /// 学生端进退步：每份有作答的课件算一次班级排名（答对多者在前，同分同名次），
    /// 只回传请求学生自己的名次序列，不泄露其他同学的分数。
    pub async fn student_growth(
        &self,
        course_id: &str,
        student_key: &str,
        expect_name: Option<&str>,
    ) -> DomainResult<StudentGrowthView> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        // 课程下架后学生端整门课都打不开，这条也不能例外：
        // 否则知道课程 id 就能继续读到自己的名次与课件标题。
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        let key = DeckAnswer::normalize_student_key(student_key);
        if key.is_empty() || key.chars().count() > DeckAnswer::MAX_STUDENT_KEY {
            return Err(DomainError::invalid("学号格式不对"));
        }
        // 学生视角只统计「已发布」的课时与课件：隐藏的还没上线，
        // 把它算进排名既不公平，也会从 title 里泄露没发布的内容。
        let (points, stu_series, roster_total) = self.collect_series(&cid, true).await?;

        // 匿名通道：姓名必须与该学号下记录的一致；对不上当作无权查看（不泄露是否存在）
        if let Some(expect) = expect_name {
            if let Some((name, _)) = stu_series.get(&key) {
                if !name.is_empty() && !name_matches(expect, name) {
                    return Err(DomainError::Forbidden);
                }
            }
        }

        let mut ranks: Vec<Option<i64>> = vec![None; points.len()];
        let mut totals: Vec<i64> = vec![0; points.len()];
        let mut mine: Vec<Option<(i64, i64)>> = vec![None; points.len()];
        for idx in 0..points.len() {
            let mut parts: Vec<(String, i64, i64)> = stu_series
                .iter()
                .filter_map(|(k, (_, series))| {
                    series
                        .get(idx)
                        .and_then(|s| *s)
                        .map(|(a, c)| (k.clone(), a, c))
                })
                .collect();
            // 答对数降序 → 作答数降序 → 学号升序（稳定）
            parts.sort_by(|x, y| y.2.cmp(&x.2).then(y.1.cmp(&x.1)).then(x.0.cmp(&y.0)));
            totals[idx] = parts.len() as i64;
            let mut prev: Option<(i64, i64)> = None;
            let mut rank = 0i64;
            for (i, (k, a, c)) in parts.iter().enumerate() {
                if prev != Some((*c, *a)) {
                    rank = i as i64 + 1;
                    prev = Some((*c, *a));
                }
                if *k == key {
                    ranks[idx] = Some(rank);
                    mine[idx] = Some((*a, *c));
                }
            }
        }

        let trend = rank_trend(&ranks);
        let answered_ranks: Vec<i64> = ranks.iter().filter_map(|r| *r).collect();
        let recent = if answered_ranks.len() >= 2 {
            let n = answered_ranks.len();
            Some(answered_ranks[n - 2] - answered_ranks[n - 1])
        } else {
            None
        };

        let s_points: Vec<StudentGrowthPoint> = points
            .iter()
            .enumerate()
            .map(|(i, p)| StudentGrowthPoint {
                material_id: p.material_id.clone(),
                title: p.title.clone(),
                lesson_title: p.lesson_title.clone(),
                questions: p.questions,
                rank: ranks[i],
                total: totals[i],
                answered: mine[i].map(|(a, _)| a).unwrap_or(0),
                correct: mine[i].map(|(_, c)| c).unwrap_or(0),
            })
            .collect();

        Ok(StudentGrowthView {
            course_id: cid.to_string(),
            student_key: key,
            points: s_points,
            trend,
            recent,
            roster_total: roster_total as i64,
        })
    }
}

/// 成长曲线的一个横轴点（一份有作答的课件）。
#[derive(Debug, Clone)]
pub struct GrowthPoint {
    pub material_id: String,
    pub title: String,
    pub lesson_title: String,
    pub questions: i64,
    pub answered: i64,
    pub correct: i64,
    pub students: i64,
}

/// 一个学生的个人曲线。
#[derive(Debug, Clone)]
pub struct GrowthStudent {
    pub key: String,
    pub name: String,
    pub answered: i64,
    pub correct: i64,
    /// 与 points 对齐；None = 这份课件没作答
    pub rates: Vec<Option<f64>>,
    /// 后半段 − 前半段（百分点）；None = 数据不足
    pub trend: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct GrowthView {
    pub course_id: String,
    pub points: Vec<GrowthPoint>,
    pub class_rates: Vec<Option<f64>>,
    pub students: Vec<GrowthStudent>,
    pub roster_total: i64,
}

/// 学生进退步的一个横轴点：这份课件里的班级排名。
#[derive(Debug, Clone)]
pub struct StudentGrowthPoint {
    pub material_id: String,
    pub title: String,
    pub lesson_title: String,
    pub questions: i64,
    /// None = 这份课件没作答
    pub rank: Option<i64>,
    /// 这份课件参与排名的人数
    pub total: i64,
    pub answered: i64,
    pub correct: i64,
}

#[derive(Debug, Clone)]
pub struct StudentGrowthView {
    pub course_id: String,
    pub student_key: String,
    pub points: Vec<StudentGrowthPoint>,
    /// 前半段平均名次 − 后半段平均名次；正 = 进步；None = 少于 4 次作答
    pub trend: Option<i64>,
    /// 最近一次相对上一次的名次变化；正 = 进步
    pub recent: Option<i64>,
    pub roster_total: i64,
}

/// AI 解题分析所需的题目摘要（标准答案已转成人类可读文字）。
#[derive(Debug, Clone)]
pub struct QuestionBrief {
    pub kind: String,
    pub question: String,
    pub options: Vec<String>,
    pub correct_answer: String,
}

fn parse_doc(material: &Material) -> DomainResult<DeckDoc> {
    let raw = material.editor_json.as_deref().ok_or(DomainError::invalid(
        "这份课件不是可视化课件，无法作答或统计",
    ))?;
    serde_json::from_str::<DeckDoc>(raw)
        .map_err(|e| DomainError::invalid(format!("课件结构损坏：{e}")))
}

/// 把标准答案转成可读文字：单选/多选下标 → 选项文字，填空原样（含 | 或换行多写法）。
pub(crate) fn readable_answer(kind: &str, options: &[String], answer: Option<&Value>) -> String {
    let pick = |i: u64| options.get(i as usize).cloned().unwrap_or_default();
    match kind {
        "single" => answer
            .and_then(|v| v.as_u64())
            .map(pick)
            .unwrap_or_default(),
        "multi" => answer
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_u64())
                    .map(pick)
                    .collect::<Vec<_>>()
                    .join("、")
            })
            .unwrap_or_default(),
        _ => answer
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
    }
}

/// 由题目块构造一条错题本记录（课件与考试共用）。题干/答案按列上限截断，避免超长写入失败。
pub(crate) fn wrong_question_from_block(
    student_key: &str,
    student_name: &str,
    course_id: &str,
    source: &str,
    source_id: &str,
    block: &DeckBlock,
    my_answer: &str,
) -> NewWrongQuestion {
    use domain::wrong_question::{MAX_ANSWER_CHARS, MAX_STEM_CHARS};
    let clip = |s: &str, max: usize| -> String { s.chars().take(max).collect() };
    let options_json = if block.options.is_empty() {
        None
    } else {
        serde_json::to_string(&block.options).ok()
    };
    NewWrongQuestion {
        student_key: student_key.to_string(),
        student_name: student_name.to_string(),
        course_id: Some(course_id.to_string()),
        source: source.to_string(),
        source_id: source_id.to_string(),
        question_id: block.id.clone(),
        q_type: block.kind.clone(),
        stem: clip(block.q.as_deref().unwrap_or_default(), MAX_STEM_CHARS),
        options_json,
        correct_answer: readable_answer(&block.kind, &block.options, block.answer.as_ref()),
        explanation: None,
        my_answer: clip(my_answer.trim(), MAX_ANSWER_CHARS),
    }
}

/// 归一化作答：单选取下标、多选按下标排序后逗号拼接、填空去首尾空白并折叠连续空白
pub(crate) fn normalize_value(kind: &str, raw: &str) -> String {
    match kind {
        "single" => raw.trim().to_string(),
        "multi" => {
            let mut idx: Vec<String> = raw
                .split([',', '，', ' '])
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            idx.sort();
            idx.dedup();
            idx.join(",")
        }
        _ => {
            let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            collapsed.to_lowercase()
        }
    }
}

/// 判断题干/答案是否可用于自动判分：问答题要求至少一个归一化后非空的关键词。
/// 生成式出题必须用它兜底，避免空关键词导致"任何作答都判对"。
pub fn block_is_gradeable(block: &DeckBlock) -> bool {
    if block.kind != "qa" {
        return block.answer.is_some();
    }
    block.answer.is_some()
        && block
            .keywords
            .iter()
            .any(|k| !normalize_value("fill", k).is_empty())
}

fn is_correct(block: &DeckBlock, kind: &str, answer: &str) -> bool {
    if kind == "qa" {
        return qa_correct(block, answer);
    }
    let Some(std) = block.answer.as_ref() else {
        return false;
    };
    match kind {
        "single" => {
            let Some(idx) = std.as_u64() else {
                return false;
            };
            answer.trim() == idx.to_string()
        }
        "multi" => {
            let Some(arr) = std.as_array() else {
                return false;
            };
            let mut want: Vec<String> = arr
                .iter()
                .filter_map(|v| v.as_u64().map(|n| n.to_string()))
                .collect();
            want.sort();
            want.dedup();
            answer == want.join(",")
        }
        _ => {
            // 填空：标准答案可用 | 或换行分隔多个可接受写法，命中任意一个都算对
            let Some(text) = std.as_str() else {
                return false;
            };
            fill_alternatives(text)
                .into_iter()
                .any(|variant| variant == answer)
        }
    }
}

/// 填空答案的多种可接受写法：支持 `|`、换行分隔；每项按填空规则归一化。
fn fill_alternatives(raw: &str) -> Vec<String> {
    raw.split(['|', '\n', '\r'])
        .map(|s| normalize_value("fill", s))
        .filter(|s| !s.is_empty())
        .collect()
}

/// 问答题判分：评分关键词全部命中算对；关键词留空=开放题，作答即计分。
fn qa_correct(block: &DeckBlock, answer: &str) -> bool {
    let kws: Vec<String> = block
        .keywords
        .iter()
        .map(|k| normalize_value("fill", k))
        .filter(|k| !k.is_empty())
        .collect();
    if kws.is_empty() {
        return true;
    }
    kws.iter().all(|k| answer.contains(k.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(v: serde_json::Value) -> DeckBlock {
        serde_json::from_value(v).expect("测试块应能解析")
    }

    /// 自由画布（PPT 式绝对定位）回归：页级 layout 与块级 box/pos 是前端渲染字段，
    /// 后端只透传（editor_json 原样存库），解析/摊平/判分都不得受这些未知字段影响。
    #[test]
    fn free_layout_fields_do_not_break_parsing_or_grading() {
        let raw = serde_json::json!({
            "v": 2,
            "pages": [{
                "id": "p1", "title": "第 1 页", "layout": "free",
                "blocks": [
                    {"id":"t1","type":"title","text":"标题","box":{"x":8,"y":6,"w":60,"h":12}},
                    {"id":"q1","type":"single","q":"1+1=?","options":["1","2"],"answer":1,
                     "box":{"x":10,"y":30,"w":40,"h":28},"pos":{"x":3,"y":-2},
                     "anim":{"type":"left","delay":0,"dur":600}},
                    {"id":"c1","type":"columns","box":{"x":55,"y":30,"w":40,"h":40},
                     "cols":[[{"id":"q2","type":"fill","q":"2+2=?","answer":"4","box":{"x":0,"y":0,"w":100,"h":50}}],[]]}
                ]
            }]
        });
        let doc: DeckDoc = serde_json::from_value(raw).expect("free 布局字段应被忽略而不是报错");
        let all = doc.all_blocks();
        assert_eq!(all.len(), 4, "columns 子块照常摊平");
        let q1 = all.iter().find(|b| b.id == "q1").unwrap();
        assert!(grade_block(q1, "1"));
        assert!(!grade_block(q1, "0"));
        let q2 = all.iter().find(|b| b.id == "q2").unwrap();
        assert!(grade_block(q2, "4"));
    }

    #[test]
    fn exam_doc_rejects_attribute_injection_and_duplicate_ids() {
        let injected = r#"{"blocks":[{"id":"q1\" onmouseover=\"alert(1)","type":"qa","q":"x"}]}"#;
        assert!(validate_exam_doc(injected).is_err());
        let duplicate = r#"{"blocks":[{"id":"q1","type":"qa"},{"id":"q1","type":"fill"}]}"#;
        assert!(validate_exam_doc(duplicate).is_err());
        let valid = r#"{"blocks":[{"id":"q-1_A","type":"qa","q":"x"}]}"#;
        assert!(validate_exam_doc(valid).is_ok());
    }

    #[test]
    fn single_grading() {
        let b = block(
            serde_json::json!({"id":"q1","type":"single","options":["A","B","C"],"answer":1}),
        );
        assert!(grade_block(&b, "1"));
        assert!(grade_block(&b, " 1 ")); // 首尾空白不影响
        assert!(!grade_block(&b, "0"));
        assert!(!grade_block(&b, ""));
        assert!(!grade_block(&b, "B")); // 只认下标，不认选项文字
    }

    #[test]
    fn multi_grading_order_and_dedup() {
        let b = block(
            serde_json::json!({"id":"q2","type":"multi","options":["A","B","C"],"answer":[0,2]}),
        );
        assert!(grade_block(&b, "0,2"));
        assert!(grade_block(&b, "2,0")); // 顺序无关
        assert!(grade_block(&b, "2，0")); // 中文逗号
        assert!(grade_block(&b, "0,0,2")); // 重复下标去重
        assert!(!grade_block(&b, "0")); // 漏选
        assert!(!grade_block(&b, "0,1,2")); // 多选
    }

    #[test]
    fn fill_grading_normalization_and_alternatives() {
        let b = block(serde_json::json!({"id":"q3","type":"fill","answer":"光|霜"}));
        assert!(grade_block(&b, "光"));
        assert!(grade_block(&b, "霜"));
        assert!(!grade_block(&b, "月"));
        let b2 = block(serde_json::json!({"id":"q4","type":"fill","answer":"Hello  World"}));
        assert!(grade_block(&b2, "hello world")); // 大小写 + 连续空白折叠
        assert!(grade_block(&b2, "  HELLO   WORLD  "));
        let b3 = block(serde_json::json!({"id":"q5","type":"fill","answer":"光\n月光\n 月色 "}));
        assert!(grade_block(&b3, "月光"));
        assert!(grade_block(&b3, "月色"));
        assert!(!grade_block(&b3, "月"));
        let b4 = block(serde_json::json!({"id":"q6","type":"fill","answer":"Light|light | LIGHT"}));
        assert!(grade_block(&b4, "light")); // 每种写法也会单独归一化
        let b5 = block(serde_json::json!({"id":"q7","type":"fill","answer":"|  \n |"}));
        assert!(!grade_block(&b5, "")); // 空写法不会被当成正确答案
    }

    #[test]
    fn qa_grading_keywords() {
        let b = block(serde_json::json!({"id":"q5","type":"qa","keywords":["训练","数据"]}));
        assert!(grade_block(&b, "模型靠数据训练出来"));
        assert!(!grade_block(&b, "模型靠训练出来")); // 缺一个关键词
        let open = block(serde_json::json!({"id":"q6","type":"qa","keywords":[]}));
        assert!(grade_block(&open, "随便写点什么")); // 开放题作答即计分
    }

    #[test]
    fn missing_standard_answer_is_never_correct() {
        let b = block(serde_json::json!({"id":"q7","type":"single","options":["A","B"]}));
        assert!(!grade_block(&b, "0"));
        let b2 = block(serde_json::json!({"id":"q8","type":"fill"}));
        assert!(!grade_block(&b2, "anything"));
    }

    #[test]
    fn anonymous_reclaim_requires_authenticated_student() {
        let name_conflict = true;
        let anonymous = StudentInfo {
            key: "2026001".to_string(),
            name: "张三".to_string(),
            authenticated: false,
        };
        let authenticated = StudentInfo {
            key: anonymous.key.clone(),
            name: anonymous.name.clone(),
            authenticated: true,
        };
        let can_reclaim = |student: &StudentInfo| {
            DeckService::can_reclaim_anonymous_answer(student, name_conflict, Some("张三"))
        };
        assert!(!can_reclaim(&anonymous), "匿名自报名册姓名不得覆盖已有作答");
        assert!(can_reclaim(&authenticated), "有效学生登录态才允许实名回收");
    }

    #[test]
    fn deck_doc_dedups_blocks_by_id() {
        let doc: DeckDoc = serde_json::from_value(serde_json::json!({
            "blocks":[{"id":"a","type":"fill"}],
            "pages":[{"blocks":[{"id":"a","type":"fill"},{"id":"b","type":"single"}]}]
        }))
        .unwrap();
        let ids: Vec<&str> = doc.all_blocks().iter().map(|b| b.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b"]);
    }
}
