use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use application::course::{CourseDetail, CourseSummary};
use domain::course::Course;
use domain::file::CourseFile;
use domain::user::TeacherAccount;

#[derive(Debug, Serialize)]
pub struct CourseJson {
    pub id: String,
    pub teacher_id: String,
    pub title: String,
    /// 科目（数学 / 物理 / 信息技术……），学生端课程卡也显示
    pub subject: String,
    pub subtitle: String,
    pub description: String,
    pub interactive_url: Option<String>,
    pub visible: bool,
    /// 讨论区是否开放（教师端据此显示开关，学生端据此决定是否显示讨论区）
    pub discussion_open: bool,
    pub created_at: DateTime<Utc>,
    pub file_count: usize,
    pub file_size: i64,
    /// 课时数、参与学生数、教学班数、最近上课时间（教师端课程筛选/侧栏展示）
    pub lesson_count: i32,
    pub student_count: i32,
    pub class_count: i32,
    pub last_live_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<FileJson>>,
}

#[derive(Debug, Serialize)]
pub struct FileJson {
    pub id: String,
    pub course_id: String,
    pub name: String,
    pub size: i64,
    pub kind: String,
    /// 分类：material = 普通资料；plan = 教案；courseware = 章节课件内部资源
    pub category: String,
    /// 磁盘上是否 gzip 压缩存储
    pub compressed: bool,
    /// 磁盘实际占用（压缩后；未压缩为 null）
    pub stored_size: Option<i64>,
    pub visible: bool,
    pub created_at: DateTime<Utc>,
    pub preview_url: String,
    pub download_url: String,
}

impl FileJson {
    pub fn from_domain(f: &CourseFile) -> Self {
        Self {
            id: f.id.clone(),
            course_id: f.course_id.to_string(),
            name: f.original_name.clone(),
            size: f.size,
            kind: f.kind.as_str().to_string(),
            category: f.category.clone(),
            compressed: f.compressed,
            stored_size: f.stored_size,
            visible: f.visible,
            created_at: f.created_at,
            preview_url: format!("/api/files/{}/raw", f.id),
            download_url: format!("/api/files/{}/download", f.id),
        }
    }
}

impl CourseJson {
    pub fn from_summary(s: &CourseSummary) -> Self {
        let mut json = Self::from_course(&s.course, Some(s.file_count), s.file_size);
        json.lesson_count = s.stat.lesson_count;
        json.student_count = s.stat.student_count;
        json.class_count = s.stat.class_count;
        json.last_live_at = s.stat.last_live_at;
        json
    }

    pub fn from_detail(d: &CourseDetail) -> Self {
        let mut json = Self::from_course(
            &d.course,
            Some(d.files.len()),
            d.files.iter().map(|f| f.size).sum(),
        );
        json.files = Some(d.files.iter().map(FileJson::from_domain).collect());
        json
    }

    fn from_course(c: &Course, file_count: Option<usize>, file_size: i64) -> Self {
        Self {
            id: c.id.to_string(),
            teacher_id: c.teacher_id.to_string(),
            title: c.title.clone(),
            subject: c.subject.clone(),
            subtitle: c.subtitle.clone(),
            description: c.description.clone(),
            interactive_url: c.interactive_url.clone(),
            visible: c.visible,
            discussion_open: c.discussion_open,
            created_at: c.created_at,
            file_count: file_count.unwrap_or(0),
            file_size,
            lesson_count: 0,
            student_count: 0,
            class_count: 0,
            last_live_at: None,
            files: None,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TeacherJson {
    pub user_id: String,
    pub real_name: String,
    pub school: String,
    pub role: String,
    /// PENDING / APPROVED / REJECTED，前端据此提示与显示审核入口
    pub approval_status: String,
    /// 绑定邮箱（可空）与是否已验证
    pub email: Option<String>,
    pub email_verified: bool,
}

impl From<&TeacherAccount> for TeacherJson {
    fn from(a: &TeacherAccount) -> Self {
        Self {
            user_id: a.id.to_string(),
            real_name: a.real_name.clone(),
            school: a.school.clone(),
            role: a.role.as_str().to_string(),
            approval_status: a.approval.as_str().to_string(),
            email: a.email.clone(),
            email_verified: a.email_verified,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct RegisterResponse {
    pub ok: bool,
    /// 是否需要等待管理员审核（当前恒为 true）
    pub pending: bool,
    pub message: String,
    pub teacher: TeacherJson,
}

#[derive(Debug, Deserialize)]
pub struct RegisterRequest {
    pub user_id: String,
    pub password: String,
    #[serde(default)]
    pub real_name: String,
    #[serde(default)]
    pub school: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    pub user_id: String,
    pub password: String,
    /// 学生“学校 + 学号”或教师学校准入的学校编号；管理员不传。
    #[serde(default)]
    pub school_id: Option<String>,
    /// 兼容旧客户端显式指定入口；留空时由服务端按账号真实角色自动识别。
    #[serde(default)]
    pub role: String,
    /// 是否“记住此设备”：延长会话到 30 天（管理员最长 1 天）
    #[serde(default)]
    pub remember_me: bool,
}

#[cfg(test)]
mod login_request_tests {
    use super::LoginRequest;

    #[test]
    fn teacher_login_carries_school_and_admin_can_omit_it() {
        let teacher: LoginRequest = serde_json::from_str(
            r#"{"user_id":"t10003","password":"secret","role":"TEACHER","school_id":"school-a"}"#,
        )
        .unwrap();
        assert_eq!(teacher.school_id.as_deref(), Some("school-a"));

        // DTO 仍允许缺少可选字段，强制选校由应用层在口令校验后执行，避免前置枚举学校。
        let without_school: LoginRequest =
            serde_json::from_str(r#"{"user_id":"teacher1","password":"secret","role":"TEACHER"}"#)
                .unwrap();
        assert!(without_school.school_id.is_none());
        let admin: LoginRequest =
            serde_json::from_str(r#"{"user_id":"admin","password":"secret","role":"ADMIN"}"#)
                .unwrap();
        assert!(admin.school_id.is_none());
    }

    #[test]
    fn automatic_role_login_omits_role_and_keeps_school() {
        let request: LoginRequest = serde_json::from_str(
            r#"{"user_id":"20260001","password":"secret","school_id":"school-a"}"#,
        )
        .unwrap();
        assert!(request.role.is_empty());
        assert_eq!(request.school_id.as_deref(), Some("school-a"));
    }

    #[test]
    fn student_login_accepts_school_and_legacy_login_omits_it() {
        let student: LoginRequest = serde_json::from_str(
            r#"{"user_id":"20260001","password":"secret","role":"STUDENT","school_id":"school-a"}"#,
        )
        .unwrap();
        assert_eq!(student.school_id.as_deref(), Some("school-a"));

        let legacy: LoginRequest = serde_json::from_str(
            r#"{"user_id":"stu_legacy","password":"secret","role":"STUDENT"}"#,
        )
        .unwrap();
        assert!(legacy.school_id.is_none());
        assert!(serde_json::from_str::<LoginRequest>(
            r#"{"user_id":"20260001","password":"secret","role":"STUDENT","school_id":"school-a","is_admin":true}"#
        )
        .is_err());
    }
}

#[derive(Debug, Serialize)]
pub struct LoginResponse {
    pub token: String,
    pub teacher: TeacherJson,
    /// 会话绝对过期时间（RFC3339），前端可据此提示
    pub expires_at: String,
    pub remember_me: bool,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub old_password: String,
    pub new_password: String,
}

#[derive(Debug, Deserialize)]
pub struct EmailRequest {
    pub email: String,
}

#[derive(Debug, Deserialize)]
pub struct EmailCodeRequest {
    pub email: String,
    pub code: String,
}

#[derive(Debug, Deserialize)]
pub struct EmailResetRequest {
    pub email: String,
    pub code: String,
    pub new_password: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateCourseRequest {
    pub title: String,
    /// 科目，留空按“其他”
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub interactive_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateCourseRequest {
    pub title: String,
    /// 科目；不传表示保持原值
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub interactive_url: Option<String>,
    #[serde(default)]
    pub visible: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ToggleFileRequest {
    pub visible: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileSourceRequest {
    pub content: String,
}
