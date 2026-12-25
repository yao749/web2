//! 课程名册 ↔ OJ 身份、课程班级 ↔ OJ 班级的**显式**映射模型。
//!
//! 这里只表达“管理员确认过的对应关系”和“一次同步会做什么”，
//! 不含 SQL、事务和 HTTP。禁止按姓名、学号或班级名推断对应关系。

use serde::{Deserialize, Serialize};

/// OJ 班级里的一条成员关系：哪个 OJ 班级、哪个 OJ 账号。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Member {
    pub class_id: i64,
    pub user_id: String,
}

/// 同步预览里的一条考试范围提示（只读展示，同步不会改动它）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncExamRef {
    pub class_id: i64,
    pub exam_id: i64,
    pub exam_name: String,
}

/// 一次受控同步的完整计划。
///
/// `fingerprint` 把预览时的名册、映射、OJ 成员与考试范围一起做摘要；
/// 确认同步时必须与重新计算的指纹一致，否则说明中途有人改了数据。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncPreview {
    pub course_class_id: String,
    pub oj_class_id: Option<i64>,
    /// 本次会加入 OJ 班级的成员
    pub add: Vec<Member>,
    /// 本次会从 OJ 班级移除的成员（仅限平台自己加进去的）
    pub remove: Vec<Member>,
    /// 人工维护、平台不会动的成员（最多 200 条明细）
    pub manual_preserved: Vec<Member>,
    /// 人工维护成员的完整数量（明细被截断时用这个显示总数）
    pub manual_preserved_count: usize,
    /// 名册里还没有 OJ 身份映射因而无法同步的学生
    pub unmapped_students: Vec<i64>,
    pub exams: Vec<SyncExamRef>,
    pub fingerprint: String,
}

/// OJ 账号候选项（仅学生角色）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OjUserEntry {
    pub user_id: String,
    pub real_name: String,
}

/// OJ 班级候选项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OjClassEntry {
    pub class_id: i64,
    pub class_name: String,
    pub teacher_id: String,
    pub school: String,
}

/// 课程侧教学班候选项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CourseClassEntry {
    pub id: String,
    pub class_name: String,
    pub enrollment_year: i16,
    pub owner_id: Option<String>,
    pub status: String,
    pub valid: bool,
}

/// 名册学生及其当前 OJ 身份映射（未映射时 `oj_user_id` 为空）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosterMappingRow {
    pub id: i64,
    pub student_no: String,
    pub student_name: String,
    pub oj_user_id: Option<String>,
}

/// 映射审计记录（只读回显，最多取最近 100 条）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MappingAuditEntry {
    pub actor_id: String,
    pub action: String,
    pub details: String,
    pub created_at: String,
}

/// 管理页一次性需要的状态：名册映射、班级映射、最近审计。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MappingState {
    pub students: Vec<RosterMappingRow>,
    pub oj_class_id: Option<i64>,
    pub audit: Vec<MappingAuditEntry>,
}

/// 分页候选列表。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OjUserPage {
    pub users: Vec<OjUserEntry>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OjClassPage {
    pub classes: Vec<OjClassEntry>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CourseClassList {
    pub classes: Vec<CourseClassEntry>,
}
