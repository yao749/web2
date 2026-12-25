//! 成绩用例：台账写入（在线考试自动 + 线下 Excel 导入）、排名与进退步分析。
//! 统一前提：在线/线下都进 grade_ledger；水平比较（同场考试不同对象）与
//! 垂直比较（同一对象跨考试）都只读这张表；得分率 score_rate 是跨考试口径。
//! 可见范围：班主任看本班；科任老师按「教师→自己的课程→课程关联班级」解析；
//! 小管理员看本校；平台管理员看全部。不按姓名/学号/班级名推断授权。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::{FixedOffset, NaiveDate, Utc};
use domain::class::{ClassStatus, SchoolClass};
use domain::course::Course;
use domain::deck::DeckAnswer;
use domain::error::{DomainError, DomainResult};
use domain::exam::{Exam, ExamSubmission};
use domain::grade::{
    compute_score_rate, offline_source_ref, parse_exam_date, validate_exam_name, validate_subject,
    GradeFilter, GradeRecord, NewGradeRecord, ProgressLabel, SOURCE_OFFLINE, SOURCE_ONLINE,
};
use domain::ports::SheetParser;
use domain::repository::{ClassRepository, CourseRepository, GradeRepository};
use domain::school_membership::SchoolRole;
use domain::school_membership_port::SchoolMembershipRepository;
use domain::user::{Role, TeacherAccount};

/// 考试批次列表里的一场考试（同校同场同科聚合）。
#[derive(Debug, Clone)]
pub struct ExamBatchView {
    pub exam_name: String,
    pub subject: String,
    pub exam_date: NaiveDate,
    pub source: String,
    pub student_count: i64,
    pub avg_rate: f64,
    pub full_score: f64,
}

/// 教师可见的班级（带关系与任教学科）。
#[derive(Debug, Clone)]
pub struct AccessibleClass {
    pub class: SchoolClass,
    /// owner / head_teacher / teacher / school_admin / admin
    pub relations: Vec<String>,
    pub subjects: Vec<String>,
}

/// 单场考试分析里的一名学生。
#[derive(Debug, Clone)]
pub struct AnalysisStudent {
    pub student_key: String,
    pub student_name: String,
    pub score: f64,
    pub full_score: f64,
    pub score_rate: f64,
    pub class_rank: i64,
    pub school_rank: Option<i64>,
    pub school_total: i64,
    pub prev_exam_name: Option<String>,
    pub prev_exam_date: Option<NaiveDate>,
    pub prev_rate: Option<f64>,
    pub delta: Option<f64>,
    pub progress: ProgressLabel,
}

/// 同一场考试同科目里某个班的平均分（全校班级平均分排名用）。
#[derive(Debug, Clone)]
pub struct ClassAvgRow {
    pub class_id: Option<String>,
    pub class_name: String,
    pub avg_rate: f64,
    pub student_count: i64,
    pub rank: i64,
}

#[derive(Debug, Clone)]
pub struct AnalysisView {
    pub exam_name: String,
    pub subject: String,
    pub exam_date: NaiveDate,
    pub source: String,
    pub full_score: f64,
    pub class_id: String,
    pub class_name: String,
    pub class_avg_rate: f64,
    pub class_avg_score: f64,
    pub class_rank_in_school: i64,
    pub school_class_total: i64,
    pub school_student_total: i64,
    pub students: Vec<AnalysisStudent>,
    pub classes: Vec<ClassAvgRow>,
}

#[derive(Debug, Clone)]
pub struct TrendPoint {
    pub exam_name: String,
    pub subject: String,
    pub exam_date: NaiveDate,
    pub avg_rate: f64,
    pub student_count: i64,
    /// 与上一个批次相比的得分率变化；第一个批次为 None。
    pub delta: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct TrendStudent {
    pub student_key: String,
    pub student_name: String,
    /// 与 points 对齐；None = 该批次没有这名学生的成绩。
    pub rates: Vec<Option<f64>>,
    /// 最近两个有成绩批次的变化；不足两次为 None。
    pub recent_delta: Option<f64>,
    pub progress: ProgressLabel,
}

#[derive(Debug, Clone)]
pub struct TrendView {
    pub class_id: String,
    pub class_name: String,
    pub points: Vec<TrendPoint>,
    pub students: Vec<TrendStudent>,
}

#[derive(Debug, Clone)]
pub struct StudentGradeItem {
    pub exam_name: String,
    pub subject: String,
    pub exam_date: NaiveDate,
    pub source: String,
    pub score: f64,
    pub full_score: f64,
    pub score_rate: f64,
    pub class_name: String,
    pub class_rank: Option<i64>,
    pub class_total: i64,
    pub school_rank: Option<i64>,
    pub school_total: i64,
    pub prev_rate: Option<f64>,
    pub delta: Option<f64>,
    pub progress: ProgressLabel,
}

#[derive(Debug, Clone)]
pub struct StudentGradesView {
    pub student_key: String,
    pub student_name: String,
    pub items: Vec<StudentGradeItem>,
}

/// 线下成绩导入的表单默认值（Excel 内对应列非空时以 Excel 为准）。
#[derive(Debug, Clone, Default)]
pub struct GradeImportForm {
    pub class_id: String,
    pub exam_name: String,
    pub subject: String,
    pub exam_date: String,
    pub full_score: String,
}

#[derive(Debug, Clone)]
pub struct GradeImportResult {
    pub class_id: String,
    pub class_name: String,
    pub exam_name: String,
    pub subject: String,
    pub exam_date: String,
    pub written: usize,
    pub errors: Vec<String>,
}

pub struct GradeService {
    grades: Arc<dyn GradeRepository>,
    courses: Arc<dyn CourseRepository>,
    classes: Arc<dyn ClassRepository>,
    parser: Arc<dyn SheetParser>,
    memberships: Arc<dyn SchoolMembershipRepository>,
}

const SUBJECT_FILTER_LIMIT: i64 = 20_000;
const PEER_LIMIT: i64 = 50_000;
const MAX_STUDENT_ITEMS: usize = 30;

impl GradeService {
    pub fn new(
        grades: Arc<dyn GradeRepository>,
        courses: Arc<dyn CourseRepository>,
        classes: Arc<dyn ClassRepository>,
        parser: Arc<dyn SheetParser>,
        memberships: Arc<dyn SchoolMembershipRepository>,
    ) -> Self {
        Self {
            grades,
            courses,
            classes,
            parser,
            memberships,
        }
    }

    // ---------------- 权限：可见班级集合 ----------------

    /// 教师可见班级：班主任（head_teacher_id）+ 任课课程关联班级 + 本人名下 + 小管理员本校 + 平台管理员全部。
    pub async fn accessible_classes(
        &self,
        account: &TeacherAccount,
    ) -> DomainResult<Vec<AccessibleClass>> {
        let mut map: BTreeMap<String, AccessibleClass> = BTreeMap::new();
        let mut push = |c: SchoolClass, relation: &str, subject: Option<&str>| {
            if c.status != ClassStatus::Active {
                return;
            }
            let entry = map.entry(c.id.clone()).or_insert_with(|| AccessibleClass {
                class: c,
                relations: Vec::new(),
                subjects: Vec::new(),
            });
            if !entry.relations.iter().any(|r| r == relation) {
                entry.relations.push(relation.to_string());
            }
            if let Some(s) = subject {
                let s = s.trim();
                if !s.is_empty() && !entry.subjects.iter().any(|x| x == s) {
                    entry.subjects.push(s.to_string());
                }
            }
        };
        if account.role == Role::Admin {
            for c in self.classes.list(None).await? {
                push(c, "admin", None);
            }
        }
        for c in self.classes.list(Some(account.id.as_str())).await? {
            push(c, "owner", None);
        }
        for c in self
            .classes
            .list_by_head_teacher(account.id.as_str())
            .await?
        {
            push(c, "head_teacher", None);
        }
        for course in self.courses.list_by_teacher(&account.id).await? {
            for c in self
                .classes
                .list_for_course(course.id.as_str(), account.id.as_str())
                .await?
            {
                push(c, "teacher", Some(course.subject.as_str()));
            }
        }
        if account.role == Role::Teacher {
            for m in self
                .memberships
                .list_active_for_user(account.id.as_str())
                .await?
            {
                if m.has_active_role(SchoolRole::SchoolAdmin) {
                    if let Ok(list) = self
                        .classes
                        .list_in_school(m.school_id().as_str(), None)
                        .await
                    {
                        for c in list {
                            push(c, "school_admin", None);
                        }
                    }
                }
            }
        }
        Ok(map.into_values().collect())
    }

    async fn accessible_class(
        &self,
        account: &TeacherAccount,
        class_id: &str,
    ) -> DomainResult<AccessibleClass> {
        let cid = class_id.trim();
        if cid.is_empty() {
            return Err(DomainError::invalid("请选择班级"));
        }
        self.accessible_classes(account)
            .await?
            .into_iter()
            .find(|c| c.class.id == cid)
            .ok_or(DomainError::NotFound)
    }

    // ---------------- 写入：在线考试自动入台账 ----------------

    /// 在线考试交卷判分后写入台账（source=online，source_ref=submission_id）。
    /// 由 ExamService 在交卷落库后旁路调用；失败只记告警不回滚交卷。
    pub async fn record_online_exam(
        &self,
        exam: &Exam,
        course: &Course,
        sub: &ExamSubmission,
    ) -> DomainResult<()> {
        let full_score = sub.total as f64;
        if full_score <= 0.0 {
            return Ok(()); // 没有题目的考试不进台账
        }
        let score = sub.score as f64;
        let score_rate = compute_score_rate(score, full_score)?;
        let snap = self
            .grades
            .resolve_course_student_class(&exam.course_id, &sub.student_key)
            .await?;
        let submitted = sub.submitted_at.unwrap_or_else(Utc::now);
        let row = NewGradeRecord {
            school_id: snap.as_ref().and_then(|s| s.school_id.clone()),
            exam_name: validate_exam_name(&exam.title)?,
            subject: validate_subject(&course.subject)?,
            exam_date: china_date(submitted),
            source: SOURCE_ONLINE.to_string(),
            source_ref: sub.id.clone(),
            course_id: Some(exam.course_id.clone()),
            exam_id: Some(exam.id.clone()),
            student_key: sub.student_key.clone(),
            student_name: sub.student_name.clone(),
            class_id: snap.as_ref().map(|s| s.class_id.clone()),
            class_name: snap.map(|s| s.class_name).unwrap_or_default(),
            score,
            full_score,
            score_rate,
        };
        self.grades.upsert_many(&[row]).await?;
        Ok(())
    }

    // ---------------- 写入：线下 Excel 导入 ----------------

    pub async fn import_offline(
        &self,
        account: &TeacherAccount,
        form: GradeImportForm,
        file_name: &str,
        bytes: &[u8],
    ) -> DomainResult<GradeImportResult> {
        let access = self.accessible_class(account, &form.class_id).await?;
        let class = access.class;
        let rows = self.parser.parse_grades(file_name, bytes)?;
        let (records, errors) = build_offline_rows(&class, &form, &rows)?;
        if records.is_empty() {
            let detail = if errors.is_empty() {
                String::new()
            } else {
                format!(
                    "：{}",
                    errors
                        .iter()
                        .take(5)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("；")
                )
            };
            return Err(DomainError::invalid(format!(
                "没有可导入的有效成绩行{detail}"
            )));
        }
        self.grades.upsert_many(&records).await?;
        let first = &records[0];
        Ok(GradeImportResult {
            class_id: class.id.clone(),
            class_name: class.class_name.clone(),
            exam_name: first.exam_name.clone(),
            subject: first.subject.clone(),
            exam_date: first.exam_date.to_string(),
            written: records.len(),
            errors,
        })
    }

    // ---------------- 查询：班级考试批次 ----------------

    pub async fn class_exams(
        &self,
        account: &TeacherAccount,
        class_id: &str,
    ) -> DomainResult<(SchoolClass, Vec<ExamBatchView>)> {
        let access = self.accessible_class(account, class_id).await?;
        let rows = self
            .grades
            .list(
                &GradeFilter {
                    class_id: Some(access.class.id.clone()),
                    ..Default::default()
                }
                .with_limit(10_000),
            )
            .await?;
        Ok((access.class, group_exam_batches(&rows)))
    }

    // ---------------- 查询：单场考试水平比较 + 学生进退步 ----------------

    pub async fn analysis(
        &self,
        account: &TeacherAccount,
        class_id: &str,
        exam_name: &str,
        subject: &str,
        exam_date: &str,
    ) -> DomainResult<AnalysisView> {
        let access = self.accessible_class(account, class_id).await?;
        let class = access.class;
        let exam_name = validate_exam_name(exam_name)?;
        let subject = validate_subject(subject)?;
        let exam_date = parse_exam_date(exam_date)?;
        let class_rows = self
            .grades
            .list(
                &GradeFilter {
                    exam_name: Some(exam_name.clone()),
                    subject: Some(subject.clone()),
                    exam_date: Some(exam_date),
                    class_id: Some(class.id.clone()),
                    ..Default::default()
                }
                .with_limit(PEER_LIMIT),
            )
            .await?;
        if class_rows.is_empty() {
            return Err(DomainError::NotFound);
        }
        let school_id = class
            .school_id
            .clone()
            .or_else(|| class_rows.iter().find_map(|r| r.school_id.clone()));
        let all = self
            .grades
            .list(
                &GradeFilter {
                    exam_name: Some(exam_name.clone()),
                    subject: Some(subject.clone()),
                    exam_date: Some(exam_date),
                    ..Default::default()
                }
                .with_limit(PEER_LIMIT),
            )
            .await?;
        let school_rows: Vec<GradeRecord> = all
            .into_iter()
            .filter(|r| r.school_id == school_id)
            .collect();

        // 垂直比较：同一批学生同科目的历史成绩（用于取上一次）
        let keys: Vec<String> = class_rows.iter().map(|r| r.student_key.clone()).collect();
        let history = self
            .grades
            .list(
                &GradeFilter {
                    subject: Some(subject.clone()),
                    student_keys: keys,
                    ..Default::default()
                }
                .with_limit(SUBJECT_FILTER_LIMIT),
            )
            .await?;
        Ok(compute_analysis(
            &class,
            &exam_name,
            &subject,
            exam_date,
            &class_rows,
            &school_rows,
            &history,
        ))
    }

    // ---------------- 查询：班级纵向趋势 ----------------

    pub async fn trend(
        &self,
        account: &TeacherAccount,
        class_id: &str,
        subject: Option<&str>,
        exam_name: Option<&str>,
    ) -> DomainResult<TrendView> {
        let access = self.accessible_class(account, class_id).await?;
        let class = access.class;
        let subject = subject
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let exam_name = exam_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let rows = self
            .grades
            .list(
                &GradeFilter {
                    class_id: Some(class.id.clone()),
                    subject,
                    exam_name,
                    ..Default::default()
                }
                .with_limit(SUBJECT_FILTER_LIMIT),
            )
            .await?;
        Ok(compute_trend(&class, &rows))
    }

    // ---------------- 查询：学生本人成绩与进退步 ----------------

    pub async fn student_grades(
        &self,
        student_key: &str,
        expect_name: Option<&str>,
    ) -> DomainResult<StudentGradesView> {
        let key = DeckAnswer::normalize_student_key(student_key);
        if key.is_empty() || key.chars().count() > DeckAnswer::MAX_STUDENT_KEY {
            return Err(DomainError::invalid("学号格式不对"));
        }
        let rows = self
            .grades
            .list(
                &GradeFilter {
                    student_key: Some(key.clone()),
                    ..Default::default()
                }
                .with_limit(500),
            )
            .await?;
        // 匿名通道：姓名须与全部记录一致（与错题本同口径），防止凭学号读走别人的成绩。
        if let Some(expect) = expect_name {
            if !rows.is_empty()
                && !rows
                    .iter()
                    .all(|r| domain::deck::name_matches(expect, &r.student_name))
            {
                return Err(DomainError::Forbidden);
            }
        }
        // 同一场考试重复写入（如 re-import）按 id 取最新一条
        let mut latest: BTreeMap<(String, String, NaiveDate), GradeRecord> = BTreeMap::new();
        for r in rows {
            let k = (r.exam_name.clone(), r.subject.clone(), r.exam_date);
            latest
                .entry(k)
                .and_modify(|old| {
                    if r.id > old.id {
                        *old = r.clone();
                    }
                })
                .or_insert(r);
        }
        let mut items_rows: Vec<GradeRecord> = latest.into_values().collect();
        items_rows.sort_by(|a, b| {
            a.exam_date
                .cmp(&b.exam_date)
                .then(a.exam_name.cmp(&b.exam_name))
                .then(a.id.cmp(&b.id))
        });

        // 逐场拉同场同科的全体成绩，算班内排名与全校排名（场次过多时只算最近 30 场，防止放大查询）
        // (班内名次, 班内人数, 全校名次, 全校人数)
        type RankSlot = (Option<i64>, i64, Option<i64>, i64);
        let mut rank_map: HashMap<(usize, String), RankSlot> = HashMap::new();
        let start_idx = items_rows.len().saturating_sub(MAX_STUDENT_ITEMS);
        for (idx, row) in items_rows.iter().enumerate() {
            if idx < start_idx {
                continue;
            }
            let peers = self
                .grades
                .list(
                    &GradeFilter {
                        exam_name: Some(row.exam_name.clone()),
                        subject: Some(row.subject.clone()),
                        exam_date: Some(row.exam_date),
                        ..Default::default()
                    }
                    .with_limit(PEER_LIMIT),
                )
                .await?;
            let (c_rank, c_total, s_rank, s_total) = compute_ranks_for_row(row, &peers);
            rank_map.insert(
                (idx, row.student_key.clone()),
                (c_rank, c_total, s_rank, s_total),
            );
        }

        let mut prev_by_subject: HashMap<String, f64> = HashMap::new();
        let mut items = Vec::with_capacity(items_rows.len());
        for (idx, r) in items_rows.iter().enumerate() {
            let prev = prev_by_subject.get(&r.subject).copied();
            let delta = prev.map(|p| round6(r.score_rate - p));
            let (class_rank, class_total, school_rank, school_total) = rank_map
                .get(&(idx, r.student_key.clone()))
                .cloned()
                .unwrap_or((None, 0, None, 0));
            items.push(StudentGradeItem {
                exam_name: r.exam_name.clone(),
                subject: r.subject.clone(),
                exam_date: r.exam_date,
                source: r.source.clone(),
                score: r.score,
                full_score: r.full_score,
                score_rate: r.score_rate,
                class_name: r.class_name.clone(),
                class_rank,
                class_total,
                school_rank,
                school_total,
                prev_rate: prev,
                delta,
                progress: ProgressLabel::from_delta(delta),
            });
            prev_by_subject.insert(r.subject.clone(), r.score_rate);
        }
        let student_name = items_rows
            .last()
            .map(|r| r.student_name.clone())
            .unwrap_or_default();
        Ok(StudentGradesView {
            student_key: key,
            student_name,
            items,
        })
    }
}

fn china_date(utc: chrono::DateTime<Utc>) -> NaiveDate {
    let off = FixedOffset::east_opt(8 * 3600).expect("valid offset");
    utc.with_timezone(&off).date_naive()
}

pub fn round6(v: f64) -> f64 {
    (v * 1_000_000.0).round() / 1_000_000.0
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

/// 线下导入：把 Excel 原始行与表单默认值合成待写台账记录，并汇总逐行错误。
pub fn build_offline_rows(
    class: &SchoolClass,
    form: &GradeImportForm,
    rows: &[domain::grade::GradeSheetRow],
) -> DomainResult<(Vec<NewGradeRecord>, Vec<String>)> {
    const MAX_ERRORS: usize = 100;
    let mut out = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let pick = |row_val: &str, form_val: &str| -> String {
        let r = row_val.trim();
        if r.is_empty() {
            form_val.trim().to_string()
        } else {
            r.to_string()
        }
    };
    for row in rows {
        let row_no = row.row_no;
        let key = DeckAnswer::normalize_student_key(&row.student_no);
        if key.is_empty() {
            errors.push(format!("第 {row_no} 行：学号为空"));
            continue;
        }
        if key.chars().count() > DeckAnswer::MAX_STUDENT_KEY {
            errors.push(format!("第 {row_no} 行：学号过长"));
            continue;
        }
        if !seen.insert(key.clone()) {
            errors.push(format!(
                "第 {row_no} 行：学号「{}」在本次表格里重复，已跳过后者",
                row.student_no.trim()
            ));
            continue;
        }
        let exam_name_raw = pick(&row.exam_name, &form.exam_name);
        let exam_name = match validate_exam_name(&exam_name_raw) {
            Ok(v) => v,
            Err(_) => {
                errors.push(format!(
                    "第 {row_no} 行：缺少考试名称（可在表单填写或 Excel「考试名称」列）"
                ));
                continue;
            }
        };
        let subject = match validate_subject(&pick(&row.subject, &form.subject)) {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("第 {row_no} 行：{e}"));
                continue;
            }
        };
        let date_raw = pick(&row.exam_date, &form.exam_date);
        let exam_date = match parse_exam_date(&date_raw) {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("第 {row_no} 行：{e}"));
                continue;
            }
        };
        let full_raw = {
            let v = pick(&row.full_score, &form.full_score);
            if v.is_empty() {
                "100".to_string()
            } else {
                v
            }
        };
        let full_score = match full_raw.parse::<f64>() {
            Ok(v) if v.is_finite() => v,
            _ => {
                errors.push(format!("第 {row_no} 行：满分「{full_raw}」不是数字"));
                continue;
            }
        };
        let score_raw = row.score.trim().trim_end_matches('分').trim().to_string();
        let score = match score_raw.parse::<f64>() {
            Ok(v) if v.is_finite() => v,
            _ => {
                errors.push(format!(
                    "第 {row_no} 行：分数「{}」不是数字",
                    row.score.trim()
                ));
                continue;
            }
        };
        let score_rate = match compute_score_rate(score, full_score) {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("第 {row_no} 行：{e}"));
                continue;
            }
        };
        let source_ref = offline_source_ref(&class.id, exam_date, &exam_name, &subject);
        out.push(NewGradeRecord {
            school_id: class.school_id.clone(),
            exam_name,
            subject,
            exam_date,
            source: SOURCE_OFFLINE.to_string(),
            source_ref,
            course_id: None,
            exam_id: None,
            student_key: key,
            student_name: row.student_name.trim().to_string(),
            class_id: Some(class.id.clone()),
            class_name: class.class_name.clone(),
            score,
            full_score,
            score_rate,
        });
        if errors.len() > MAX_ERRORS {
            errors.truncate(MAX_ERRORS);
            errors.push("错误行过多，仅显示前 100 条".to_string());
            break;
        }
    }
    Ok((out, errors))
}

/// 同校同场同科按 (exam_date, exam_name, subject) 聚合成考试批次。
pub fn group_exam_batches(rows: &[GradeRecord]) -> Vec<ExamBatchView> {
    let mut map: BTreeMap<(NaiveDate, String, String), Vec<&GradeRecord>> = BTreeMap::new();
    for r in rows {
        map.entry((r.exam_date, r.exam_name.clone(), r.subject.clone()))
            .or_default()
            .push(r);
    }
    let mut out: Vec<ExamBatchView> = map
        .into_iter()
        .map(|((exam_date, exam_name, subject), list)| {
            // 同一学生取 id 最大的一条
            let mut by_student: HashMap<&str, &GradeRecord> = HashMap::new();
            for r in &list {
                by_student
                    .entry(r.student_key.as_str())
                    .and_modify(|old| {
                        if r.id > old.id {
                            *old = r;
                        }
                    })
                    .or_insert(r);
            }
            let picked: Vec<&GradeRecord> = by_student.into_values().collect();
            let avg = picked.iter().map(|r| r.score_rate).sum::<f64>() / picked.len() as f64;
            let sources: HashSet<&str> = picked.iter().map(|r| r.source.as_str()).collect();
            let source = if sources.len() == 1 {
                sources
                    .into_iter()
                    .next()
                    .unwrap_or(SOURCE_OFFLINE)
                    .to_string()
            } else {
                "mixed".to_string()
            };
            let full = picked.iter().map(|r| r.full_score).fold(0.0_f64, f64::max);
            ExamBatchView {
                exam_name,
                subject,
                exam_date,
                source,
                student_count: picked.len() as i64,
                avg_rate: round4(avg),
                full_score: full,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.exam_date
            .cmp(&a.exam_date)
            .then(a.exam_name.cmp(&b.exam_name))
            .then(a.subject.cmp(&b.subject))
    });
    out
}

/// 对按得分率降序排好的数组分配名次（并列同名次，如 1,2,2,4）。
pub fn rank_desc(rates: &[f64]) -> Vec<i64> {
    let mut out = Vec::with_capacity(rates.len());
    let mut prev: Option<f64> = None;
    let mut rank = 0i64;
    for (i, v) in rates.iter().enumerate() {
        let r = round6(*v);
        if prev != Some(r) {
            rank = i as i64 + 1;
            prev = Some(r);
        }
        out.push(rank);
    }
    out
}

/// 从同一场同科的全体记录里算某条记录的班内名次与全校名次：
/// 返回 (班内名次, 班内人数, 全校名次, 全校人数)。
fn compute_ranks_for_row(
    row: &GradeRecord,
    peers: &[GradeRecord],
) -> (Option<i64>, i64, Option<i64>, i64) {
    // 去掉同一学生在同一场考试的重复行（取 id 最大）
    let mut best: HashMap<&str, &GradeRecord> = HashMap::new();
    for p in peers {
        best.entry(p.student_key.as_str())
            .and_modify(|old| {
                if p.id > old.id {
                    *old = p;
                }
            })
            .or_insert(p);
    }
    // 全校
    let mut school: Vec<&GradeRecord> = best.values().copied().collect();
    school.sort_by(|a, b| {
        round6(b.score_rate)
            .partial_cmp(&round6(a.score_rate))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.student_key.cmp(&b.student_key))
    });
    let school_rates: Vec<f64> = school.iter().map(|r| r.score_rate).collect();
    let school_ranks = rank_desc(&school_rates);
    let school_total = school.len() as i64;
    let school_rank = school
        .iter()
        .zip(school_ranks.iter())
        .find(|(r, _)| r.id == row.id)
        .map(|(_, k)| *k);

    // 班内：按 class_id 优先，缺失时按 class_name 快照
    let same_class = |r: &&GradeRecord| -> bool {
        match (&r.class_id, &row.class_id) {
            (Some(a), Some(b)) => a == b,
            _ => !row.class_name.is_empty() && r.class_name == row.class_name,
        }
    };
    let mut class_only: Vec<&GradeRecord> = school.iter().copied().filter(same_class).collect();
    class_only.sort_by(|a, b| {
        round6(b.score_rate)
            .partial_cmp(&round6(a.score_rate))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.student_key.cmp(&b.student_key))
    });
    let class_rates: Vec<f64> = class_only.iter().map(|r| r.score_rate).collect();
    let class_ranks = rank_desc(&class_rates);
    let class_rank = class_only
        .iter()
        .zip(class_ranks.iter())
        .find(|(r, _)| r.id == row.id)
        .map(|(_, k)| *k);
    let class_total = class_only.len() as i64;
    (class_rank, class_total, school_rank, school_total)
}

/// 单场考试分析（纯计算，便于单测）。
pub fn compute_analysis(
    class: &SchoolClass,
    exam_name: &str,
    subject: &str,
    exam_date: NaiveDate,
    class_rows: &[GradeRecord],
    school_rows: &[GradeRecord],
    history_rows: &[GradeRecord],
) -> AnalysisView {
    // 同一学生取最新一条
    let dedupe = |rows: &[GradeRecord]| -> Vec<GradeRecord> {
        let mut best: HashMap<String, GradeRecord> = HashMap::new();
        for r in rows {
            best.entry(r.student_key.clone())
                .and_modify(|old| {
                    if r.id > old.id {
                        *old = r.clone();
                    }
                })
                .or_insert_with(|| r.clone());
        }
        best.into_values().collect()
    };
    let mut my_class = dedupe(class_rows);
    my_class.sort_by(|a, b| {
        round6(b.score_rate)
            .partial_cmp(&round6(a.score_rate))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.student_key.cmp(&b.student_key))
    });
    let class_rates: Vec<f64> = my_class.iter().map(|r| r.score_rate).collect();
    let class_ranks = rank_desc(&class_rates);

    // 全校排序（同学科同场）
    let mut school = dedupe(school_rows);
    school.sort_by(|a, b| {
        round6(b.score_rate)
            .partial_cmp(&round6(a.score_rate))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.student_key.cmp(&b.student_key))
    });
    let school_rates: Vec<f64> = school.iter().map(|r| r.score_rate).collect();
    let school_ranks = rank_desc(&school_rates);
    let mut school_rank_map: HashMap<String, i64> = HashMap::new();
    for (r, k) in school.iter().zip(school_ranks.iter()) {
        school_rank_map
            .entry(r.student_key.clone())
            .and_modify(|old| {
                if *k < *old {
                    *old = *k;
                }
            })
            .or_insert(*k);
    }
    let school_total = school.len() as i64;

    // 全校班级平均分排名
    let class_key = |r: &GradeRecord| -> String {
        r.class_id
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("name:{}", r.class_name))
    };
    let mut by_class: BTreeMap<String, (Option<String>, String, Vec<f64>)> = BTreeMap::new();
    for r in &school {
        let entry = by_class
            .entry(class_key(r))
            .or_insert_with(|| (r.class_id.clone(), r.class_name.clone(), Vec::new()));
        entry.2.push(r.score_rate);
    }
    let mut class_avgs: Vec<(Option<String>, String, f64, i64)> = by_class
        .into_values()
        .map(|(cid, cname, rates)| {
            let avg = rates.iter().sum::<f64>() / rates.len() as f64;
            (cid, cname, round6(avg), rates.len() as i64)
        })
        .collect();
    class_avgs.sort_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    let avg_rates: Vec<f64> = class_avgs.iter().map(|c| c.2).collect();
    let avg_ranks = rank_desc(&avg_rates);
    let classes: Vec<ClassAvgRow> = class_avgs
        .iter()
        .zip(avg_ranks.iter())
        .map(|((cid, cname, avg, n), rank)| ClassAvgRow {
            class_id: cid.clone(),
            class_name: cname.clone(),
            avg_rate: round4(*avg),
            student_count: *n,
            rank: *rank,
        })
        .collect();
    let my_avg_rate = if my_class.is_empty() {
        0.0
    } else {
        class_rates.iter().sum::<f64>() / class_rates.len() as f64
    };
    let my_avg_score = if my_class.is_empty() {
        0.0
    } else {
        my_class.iter().map(|r| r.score).sum::<f64>() / my_class.len() as f64
    };
    let my_class_row = classes.iter().find(|c| match (&c.class_id, &class.id) {
        (Some(a), _) if a == &class.id => true,
        (None, _) => c.class_name == class.class_name,
        _ => false,
    });
    let class_rank_in_school = my_class_row.map(|c| c.rank).unwrap_or(0);
    let school_class_total = classes.len() as i64;

    // 每个学生的上一次同科成绩（exam_date 更早的最近一次）
    let mut prev_map: HashMap<String, &GradeRecord> = HashMap::new();
    for h in history_rows {
        if h.exam_date >= exam_date {
            continue;
        }
        prev_map
            .entry(h.student_key.clone())
            .and_modify(|old| {
                if (h.exam_date, h.id) > (old.exam_date, old.id) {
                    *old = h;
                }
            })
            .or_insert(h);
    }

    let students: Vec<AnalysisStudent> = my_class
        .iter()
        .zip(class_ranks.iter())
        .map(|(r, c_rank)| {
            let prev = prev_map.get(&r.student_key).copied();
            let prev_rate = prev.map(|p| p.score_rate);
            let delta = prev_rate.map(|p| round6(r.score_rate - p));
            AnalysisStudent {
                student_key: r.student_key.clone(),
                student_name: r.student_name.clone(),
                score: r.score,
                full_score: r.full_score,
                score_rate: r.score_rate,
                class_rank: *c_rank,
                school_rank: school_rank_map.get(&r.student_key).copied(),
                school_total,
                prev_exam_name: prev.map(|p| p.exam_name.clone()),
                prev_exam_date: prev.map(|p| p.exam_date),
                prev_rate,
                delta,
                progress: ProgressLabel::from_delta(delta),
            }
        })
        .collect();

    let sources: HashSet<&str> = my_class.iter().map(|r| r.source.as_str()).collect();
    let source = if sources.len() == 1 {
        sources
            .into_iter()
            .next()
            .unwrap_or(SOURCE_OFFLINE)
            .to_string()
    } else {
        "mixed".to_string()
    };
    let full_score = my_class
        .iter()
        .map(|r| r.full_score)
        .fold(0.0_f64, f64::max);

    AnalysisView {
        exam_name: exam_name.to_string(),
        subject: subject.to_string(),
        exam_date,
        source,
        full_score,
        class_id: class.id.clone(),
        class_name: class.class_name.clone(),
        class_avg_rate: round4(my_avg_rate),
        class_avg_score: round4(my_avg_score),
        class_rank_in_school,
        school_class_total,
        school_student_total: school_total,
        students,
        classes,
    }
}

/// 班级纵向趋势（纯计算）：按 (exam_date, exam_name, subject) 形成时间序列。
pub fn compute_trend(class: &SchoolClass, rows: &[GradeRecord]) -> TrendView {
    let mut groups: BTreeMap<(NaiveDate, String, String), Vec<&GradeRecord>> = BTreeMap::new();
    for r in rows {
        groups
            .entry((r.exam_date, r.exam_name.clone(), r.subject.clone()))
            .or_default()
            .push(r);
    }
    let mut points: Vec<TrendPoint> = Vec::new();
    // 学生序列：先按班内学生集合固定列顺序
    let mut student_names: BTreeMap<String, String> = BTreeMap::new();
    let mut point_students: Vec<HashMap<String, f64>> = Vec::new();
    for ((exam_date, exam_name, subject), list) in groups {
        let mut by_student: HashMap<String, &GradeRecord> = HashMap::new();
        for r in &list {
            by_student
                .entry(r.student_key.clone())
                .and_modify(|old| {
                    if r.id > old.id {
                        *old = r;
                    }
                })
                .or_insert(r);
        }
        let mut rates: HashMap<String, f64> = HashMap::new();
        for (k, r) in &by_student {
            rates.insert(k.clone(), r.score_rate);
            if !r.student_name.trim().is_empty() {
                student_names.insert(k.clone(), r.student_name.clone());
            } else {
                student_names.entry(k.clone()).or_default();
            }
        }
        let avg = if by_student.is_empty() {
            0.0
        } else {
            by_student.values().map(|r| r.score_rate).sum::<f64>() / by_student.len() as f64
        };
        let delta = points.last().map(|p| round6(avg - p.avg_rate));
        points.push(TrendPoint {
            exam_name,
            subject,
            exam_date,
            avg_rate: round4(avg),
            student_count: by_student.len() as i64,
            delta,
        });
        point_students.push(rates);
    }
    let students: Vec<TrendStudent> = student_names
        .into_iter()
        .map(|(key, name)| {
            let rates: Vec<Option<f64>> = point_students
                .iter()
                .map(|m| m.get(&key).copied())
                .collect();
            let present: Vec<f64> = rates.iter().filter_map(|r| *r).collect();
            let recent_delta = if present.len() >= 2 {
                let n = present.len();
                Some(round6(present[n - 1] - present[n - 2]))
            } else {
                None
            };
            TrendStudent {
                student_key: key,
                student_name: name,
                rates,
                recent_delta,
                progress: ProgressLabel::from_delta(recent_delta),
            }
        })
        .collect();
    TrendView {
        class_id: class.id.clone(),
        class_name: class.class_name.clone(),
        points,
        students,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cls(id: &str, name: &str, school: Option<&str>) -> SchoolClass {
        SchoolClass {
            id: id.to_string(),
            class_name: name.to_string(),
            class_type: "homeroom".to_string(),
            enrollment_year: 2024,
            owner_id: None,
            head_teacher_id: None,
            head_teacher_name: None,
            school_id: school.map(|s| s.to_string()),
            status: ClassStatus::Active,
            created_at: Utc::now(),
            expires_at: Utc::now(),
            expired_at: None,
            student_count: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rec(
        id: i64,
        class_id: &str,
        class_name: &str,
        key: &str,
        name: &str,
        date: &str,
        subject: &str,
        score: f64,
        full: f64,
    ) -> GradeRecord {
        GradeRecord {
            id,
            school_id: Some("s1".to_string()),
            exam_name: if date == "2026-10-01" {
                "期中".into()
            } else {
                "月考".into()
            },
            subject: subject.to_string(),
            exam_date: parse_exam_date(date).unwrap(),
            source: "offline".to_string(),
            source_ref: format!("ref{id}"),
            course_id: None,
            exam_id: None,
            student_key: key.to_string(),
            student_name: name.to_string(),
            class_id: Some(class_id.to_string()),
            class_name: class_name.to_string(),
            score,
            full_score: full,
            score_rate: compute_score_rate(score, full).unwrap(),
        }
    }

    #[test]
    fn ranks_are_competition_style() {
        assert_eq!(rank_desc(&[0.9, 0.8, 0.8, 0.5]), vec![1, 2, 2, 4]);
    }

    #[test]
    fn analysis_ranks_and_progress() {
        let c1 = cls("c1", "一班", Some("s1"));
        let class_rows = vec![
            rec(
                1,
                "c1",
                "一班",
                "a",
                "甲",
                "2026-11-01",
                "数学",
                90.0,
                100.0,
            ),
            rec(
                2,
                "c1",
                "一班",
                "b",
                "乙",
                "2026-11-01",
                "数学",
                80.0,
                100.0,
            ),
            rec(
                3,
                "c1",
                "一班",
                "c",
                "丙",
                "2026-11-01",
                "数学",
                70.0,
                100.0,
            ),
        ];
        let school_rows = vec![
            class_rows[0].clone(),
            class_rows[1].clone(),
            class_rows[2].clone(),
            rec(
                4,
                "c2",
                "二班",
                "d",
                "丁",
                "2026-11-01",
                "数学",
                100.0,
                100.0,
            ),
            rec(
                5,
                "c2",
                "二班",
                "e",
                "戊",
                "2026-11-01",
                "数学",
                60.0,
                100.0,
            ),
        ];
        // 历史：甲上次 0.7、乙上次 0.9、丙无
        let history = vec![
            rec(
                10,
                "c1",
                "一班",
                "a",
                "甲",
                "2026-10-01",
                "数学",
                70.0,
                100.0,
            ),
            rec(
                11,
                "c1",
                "一班",
                "b",
                "乙",
                "2026-10-01",
                "数学",
                90.0,
                100.0,
            ),
        ];
        let v = compute_analysis(
            &c1,
            "月考",
            "数学",
            parse_exam_date("2026-11-01").unwrap(),
            &class_rows,
            &school_rows,
            &history,
        );
        // 班内名次
        assert_eq!(v.students[0].student_key, "a");
        assert_eq!(v.students[0].class_rank, 1);
        assert_eq!(v.students[1].class_rank, 2);
        assert_eq!(v.students[2].class_rank, 3);
        // 全校名次：d=1, a=2, b=3, c=4, e=5
        assert_eq!(v.students[0].school_rank, Some(2));
        assert_eq!(v.students[1].school_rank, Some(3));
        assert_eq!(v.students[2].school_rank, Some(4));
        assert_eq!(v.school_student_total, 5);
        // 班级平均分：(0.9+0.8+0.7)/3=0.8；二班 0.8 → 并列第 1
        assert_eq!(v.class_rank_in_school, 1);
        assert_eq!(v.school_class_total, 2);
        assert_eq!(v.classes[0].rank, 1);
        assert_eq!(v.classes[1].rank, 1);
        // 进退步
        assert_eq!(v.students[0].progress, ProgressLabel::Up);
        assert_eq!(v.students[1].progress, ProgressLabel::Down);
        assert_eq!(v.students[2].progress, ProgressLabel::First);
        assert_eq!(v.students[0].delta, Some(0.2));
    }

    #[test]
    fn trend_series_and_student_delta() {
        let c1 = cls("c1", "一班", Some("s1"));
        let rows = vec![
            rec(
                1,
                "c1",
                "一班",
                "a",
                "甲",
                "2026-10-01",
                "数学",
                60.0,
                100.0,
            ),
            rec(
                2,
                "c1",
                "一班",
                "b",
                "乙",
                "2026-10-01",
                "数学",
                80.0,
                100.0,
            ),
            rec(
                3,
                "c1",
                "一班",
                "a",
                "甲",
                "2026-11-01",
                "数学",
                90.0,
                100.0,
            ),
        ];
        let t = compute_trend(&c1, &rows);
        assert_eq!(t.points.len(), 2);
        assert_eq!(t.points[0].avg_rate, 0.7);
        assert_eq!(t.points[1].avg_rate, 0.9);
        assert_eq!(t.points[1].delta, Some(0.2));
        let a = t.students.iter().find(|s| s.student_key == "a").unwrap();
        assert_eq!(a.rates, vec![Some(0.6), Some(0.9)]);
        assert_eq!(a.recent_delta, Some(0.3));
        assert_eq!(a.progress, ProgressLabel::Up);
    }

    #[test]
    fn offline_rows_validate_and_dedupe() {
        let c1 = cls("c1", "一班", Some("s1"));
        let form = GradeImportForm {
            class_id: "c1".into(),
            exam_name: "期中考试".into(),
            subject: "数学".into(),
            exam_date: "2026-11-01".into(),
            full_score: "".into(),
        };
        let mk = |row_no: usize, no: &str, score: &str| domain::grade::GradeSheetRow {
            row_no,
            student_no: no.into(),
            student_name: "张三".into(),
            class_name: String::new(),
            exam_name: String::new(),
            subject: String::new(),
            exam_date: String::new(),
            full_score: String::new(),
            score: score.into(),
        };
        let rows = vec![
            mk(2, " S001 ", "90"),
            mk(3, "s001", "88"),   // 重复学号
            mk(4, "s002", "120"),  // 超满分
            mk(5, "s003", "缺考"), // 非数字
            domain::grade::GradeSheetRow {
                row_no: 6,
                student_no: "S004".into(),
                student_name: "李四".into(),
                class_name: String::new(),
                exam_name: "期末考试".into(),
                subject: "语文".into(),
                exam_date: "2026/12/1".into(),
                full_score: "150".into(),
                score: "120".into(),
            },
        ];
        let (out, errs) = build_offline_rows(&c1, &form, &rows).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].student_key, "s001");
        assert_eq!(out[0].score_rate, 0.9);
        // Excel 列非空时覆盖表单默认值
        assert_eq!(out[1].exam_name, "期末考试");
        assert_eq!(out[1].subject, "语文");
        assert_eq!(out[1].exam_date.to_string(), "2026-12-01");
        assert_eq!(out[1].score_rate, 0.8);
        assert_eq!(errs.len(), 3, "重复/超满分/非数字各一条：{errs:?}");
        // 同一班同一场同一科重导：批次键稳定
        let (again, _) = build_offline_rows(&c1, &form, &rows[0..1]).unwrap();
        assert_eq!(again[0].source_ref, out[0].source_ref);
    }
}
