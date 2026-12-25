use axum::body::Body;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::StreamExt;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio_util::io::ReaderStream;

use crate::cache::{cached_json_response, CachedJson};
use crate::dto::*;
use crate::error::ApiError;
use crate::middleware::{Admin, CurrentUser, Teacher};
use crate::state::AppState;
use application::auth::{LoginDevice, RegisterCommand};
use application::course::CreateCourseCommand;
use application::upload::FileView;
use domain::user::Role;

/// CSP 头名（http crate 的常量版本不一，这里直接固定字符串）
const CSP_HEADER: header::HeaderName = header::HeaderName::from_static("content-security-policy");

/// 用户上传内容里「可能在浏览器里当文档执行脚本」的类型，统一降级到无同源权限的沙箱。
const SANDBOX_CSP: &str = "sandbox allow-scripts allow-forms allow-modals";

/// SVG / XHTML / XML 也是活动文档：只按 `kind == Html` 加沙箱会漏掉它们。
/// 这里按真实 MIME 判定，避免有人把 `.svg` 归为图片就绕过 CSP。
fn needs_sandbox(kind: domain::file::FileKind, mime: &str) -> bool {
    matches!(kind, domain::file::FileKind::Html)
        || mime.contains("svg")
        || mime.contains("xhtml")
        || mime.ends_with("+xml")
        || mime == "application/xml"
        || mime == "text/xml"
}

/// 只有这些“被动内容”才允许浏览器内联打开。
/// 其余类型（JS/CSS/未知二进制/压缩包等）一律 attachment，
/// 即使扩展名/MIME 被伪装，也不会在站点同源里当活动文档执行。
fn is_safe_inline(mime: &str) -> bool {
    mime.starts_with("image/png")
        || mime.starts_with("image/jpeg")
        || mime.starts_with("image/gif")
        || mime.starts_with("image/webp")
        || mime.starts_with("image/bmp")
        || mime.starts_with("image/avif")
        || mime.starts_with("application/pdf")
        || mime.starts_with("video/")
        || mime.starts_with("audio/")
        || mime.starts_with("text/plain")
}

fn needs_attachment(kind: domain::file::FileKind, mime: &str) -> bool {
    !is_safe_inline(mime) && !needs_sandbox(kind, mime)
}

/// 公开探针只暴露负载均衡所需的最小状态；缓存命中率和 Redis 故障计数留在进程内部，
/// 避免未登录用户借助公开接口观察平台内部拓扑与运行细节。
fn health_payload(ready: bool) -> serde_json::Value {
    json!({
        "ok": ready,
        "service": "course-service",
        "database": if ready { "ready" } else { "unavailable" },
    })
}

pub async fn health(State(st): State<AppState>) -> impl IntoResponse {
    let ready = (st.db_ready)().await;
    let status = if ready {
        axum::http::StatusCode::OK
    } else {
        axum::http::StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(health_payload(ready)))
}

pub async fn register(
    State(st): State<AppState>,
    Json(req): Json<RegisterRequest>,
) -> Result<Json<RegisterResponse>, ApiError> {
    let account = st
        .auth
        .register_teacher(RegisterCommand {
            user_id: req.user_id,
            password: req.password,
            real_name: req.real_name,
            school: req.school,
        })
        .await?;
    // 不再自动登录：新注册的教师必须先由管理员批准
    Ok(Json(RegisterResponse {
        ok: true,
        pending: true,
        message: "注册已提交，等待管理员审核通过后即可登录".to_string(),
        teacher: (&account).into(),
    }))
}

/// GET /api/schools/:school_id/teachers/pending —— 小管理员查看本校待审核教师。
pub async fn school_pending_teachers(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(school_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = st
        .auth
        .pending_teachers_for_school(&account, &school_id)
        .await?;
    Ok(Json(
        json!({ "teachers": list.iter().map(TeacherJson::from).collect::<Vec<_>>() }),
    ))
}

async fn review_school_teacher(
    st: AppState,
    account: domain::user::TeacherAccount,
    school_id: String,
    id: String,
    approve: bool,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = st
        .auth
        .review_teacher_for_school(&account, &school_id, &id, approve)
        .await?;
    Ok(Json(
        json!({ "ok": true, "teacher": TeacherJson::from(&account) }),
    ))
}

/// POST /api/schools/:school_id/teachers/:id/approve
pub async fn school_approve_teacher(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    review_school_teacher(st, account, school_id, id, true).await
}

/// POST /api/schools/:school_id/teachers/:id/reject
pub async fn school_reject_teacher(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path((school_id, id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    review_school_teacher(st, account, school_id, id, false).await
}

/// GET /api/admin/teachers/pending —— 管理员查看待审核教师
pub async fn admin_pending_teachers(
    State(st): State<AppState>,
    Admin(_admin): Admin,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = st.auth.pending_teachers(200).await?;
    let items: Vec<TeacherJson> = list.iter().map(TeacherJson::from).collect();
    Ok(Json(json!({ "teachers": items })))
}

/// POST /api/admin/teachers/:id/approve —— 批准注册
pub async fn admin_approve_teacher(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = st.auth.review_teacher(&admin, &id, true).await?;
    Ok(Json(
        json!({ "ok": true, "teacher": TeacherJson::from(&account) }),
    ))
}

/// POST /api/admin/teachers/:id/reject —— 拒绝注册
pub async fn admin_reject_teacher(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = st.auth.review_teacher(&admin, &id, false).await?;
    Ok(Json(
        json!({ "ok": true, "teacher": TeacherJson::from(&account) }),
    ))
}

pub async fn login(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<LoginRequest>,
) -> Result<Response, ApiError> {
    // 新登录页不选身份：留空时由账号真实角色决定入口。
    // 旧客户端仍可显式指定角色，服务端继续校验角色与学校准入。
    let expected_role = if req.role.trim().is_empty() {
        None
    } else {
        Some(Role::parse(req.role.trim())?)
    };
    // 设备标识由服务端首次登录签发，之后放在 HttpOnly cookie 里复用；
    // 它不是 MAC/指纹，只是“这台浏览器”的会话归属标签。
    let ua = crate::session_handlers::user_agent(&headers);
    let device_id = crate::session_handlers::device_id_from_cookie(&headers)
        .unwrap_or_else(crate::session_handlers::new_device_id);
    let outcome = st
        .auth
        .login(
            &req.user_id,
            &req.password,
            expected_role,
            req.school_id.as_deref(),
            LoginDevice {
                device_id: device_id.clone(),
                device_label: crate::session_handlers::device_label(&ua),
                ip: crate::session_handlers::client_ip(&headers),
                ua,
                remember_me: req.remember_me,
            },
        )
        .await?;
    let token = outcome.token.clone();
    // 页面导航带不了 Authorization 头，登录后发一个 HttpOnly 会话 cookie：
    // 页面入口用它做服务端 303 拦截，`<img>/<iframe>/下载` 用它做文件直链鉴权。
    // API 写操作仍只认 Bearer，cookie 不能拿来调接口。
    let secure = request_is_https(&headers, st.tls_port);
    let max_age = if outcome.remember_me {
        format!("; Max-Age={}", outcome.ttl_secs)
    } else {
        String::new()
    };
    let session_cookie = format!(
        "cs_session={token}; HttpOnly; SameSite=Lax; Path=/{max_age}{}",
        if secure { "; Secure" } else { "" }
    );
    // 设备 cookie 单独一年，换 token 也能认出同一台浏览器
    let device_cookie = format!(
        "cs_device={device_id}; HttpOnly; SameSite=Lax; Path=/; Max-Age=31536000{}",
        if secure { "; Secure" } else { "" }
    );
    let mut res = Json(LoginResponse {
        token,
        teacher: (&outcome.account).into(),
        expires_at: outcome.expires_at.to_rfc3339(),
        remember_me: outcome.remember_me,
    })
    .into_response();
    for value in [session_cookie, device_cookie] {
        if let Ok(v) = HeaderValue::from_str(&value) {
            res.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    Ok(res)
}

/// POST /api/auth/logout —— 清 cookie 并**服务端吊销**在线会话，
/// 使所有旧 Bearer（含遗留空 sid）立即失效，而非等到 exp。
pub async fn logout(State(st): State<AppState>, headers: axum::http::HeaderMap) -> Response {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            headers
                .get(header::COOKIE)
                .and_then(|v| v.to_str().ok())
                .and_then(|c| {
                    c.split(';')
                        .find_map(|p| p.trim().strip_prefix("cs_session="))
                })
                .map(str::to_string)
        });
    if let Some(t) = token {
        st.auth.logout_by_token(&t).await;
    }
    let secure = request_is_https(&headers, st.tls_port);
    let cookie = format!(
        "cs_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{}",
        if secure { "; Secure" } else { "" }
    );
    let mut res = Json(json!({ "ok": true })).into_response();
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

/// 请求是否走 HTTPS：反代看 x-forwarded-proto；直连看 Host 端口是否等于 TLS 监听端口。
fn request_is_https(headers: &axum::http::HeaderMap, tls_port: u16) -> bool {
    if headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
    {
        return true;
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    match host.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) {
        Some(p) => p == tls_port,
        None => tls_port == 443,
    }
}

pub async fn me(CurrentUser(account): CurrentUser) -> Json<TeacherJson> {
    Json((&account).into())
}

/// 当前教师自己的学科资质与平台能力（不暴露授权操作）。
pub async fn my_platform_capabilities(
    State(st): State<AppState>,
    CurrentUser(account): CurrentUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(
        st.platform_capabilities
            .list_teacher(account.id.as_str())
            .await?,
    ))
}

/// 管理员查看可配置的平台能力目录。
pub async fn admin_capability_catalog(
    State(st): State<AppState>,
    Admin(_admin): Admin,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(
        json!({"capabilities": st.platform_capabilities.list_catalog().await?}),
    ))
}

/// 管理员查看教师学科/能力授权。
pub async fn admin_teacher_oj_identity(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(
        st.platform_capabilities
            .list_oj_identity(&admin, &id)
            .await?,
    ))
}

/// 管理员显式绑定/解除教师课程账号与 OJ 教师账号。
pub async fn admin_set_teacher_oj_identity(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<String>,
    Json(req): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let oj_user_id = req
        .get("oj_user_id")
        .and_then(|v| v.as_str())
        .filter(|v| !v.trim().is_empty());
    st.platform_capabilities
        .set_oj_identity(&admin, &id, oj_user_id)
        .await?;
    Ok(Json(
        json!({"ok": true, "platform_user_id": id, "oj_user_id": oj_user_id}),
    ))
}

pub async fn admin_teacher_capabilities(
    State(st): State<AppState>,
    Admin(_admin): Admin,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(st.platform_capabilities.list_teacher(&id).await?))
}

/// 管理员显式授予或撤销平台能力。
pub async fn admin_set_teacher_capability(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path((id, key)): Path<(String, String)>,
    Json(req): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let granted = req
        .get("granted")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| ApiError(domain::error::DomainError::invalid("granted 必须为布尔值")))?;
    st.platform_capabilities
        .set_capability(&admin, &id, &key, granted)
        .await?;
    Ok(Json(
        json!({"ok": true, "teacher_id": id, "capability_key": key, "granted": granted}),
    ))
}

/// 管理员显式授予或撤销教师学科资格。
pub async fn admin_set_teacher_subject(
    State(st): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<String>,
    Json(req): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let subject = req
        .get("subject")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ApiError(domain::error::DomainError::invalid("subject 必须为字符串")))?;
    let qualified = req
        .get("qualified")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| {
            ApiError(domain::error::DomainError::invalid(
                "qualified 必须为布尔值",
            ))
        })?;
    st.platform_capabilities
        .set_subject(&admin, &id, subject, qualified)
        .await?;
    Ok(Json(
        json!({"ok": true, "teacher_id": id, "subject": subject, "qualified": qualified}),
    ))
}

/// 同平台只读身份核验：仅接受 HttpOnly 平台会话，不签发新 token。
/// POST /api/auth/change-password —— 已登录用户修改自己的登录口令。
pub async fn change_password(
    State(st): State<AppState>,
    CurrentUser(account): CurrentUser,
    Json(req): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    st.auth
        .change_password(&account, &req.old_password, &req.new_password)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /api/auth/email/bind-request —— 登录态申请绑定邮箱（发验证码）。
pub async fn email_bind_request(
    State(st): State<AppState>,
    CurrentUser(account): CurrentUser,
    Json(req): Json<crate::dto::EmailRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    st.auth.bind_request(&account, &req.email).await?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /api/auth/email/bind-confirm —— 校验验证码后绑定邮箱。
pub async fn email_bind_confirm(
    State(st): State<AppState>,
    CurrentUser(account): CurrentUser,
    Json(req): Json<crate::dto::EmailCodeRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    st.auth
        .bind_confirm(&account, &req.email, &req.code)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /api/auth/email/reset-request —— 忘记密码：向已绑定邮箱发重置验证码（不枚举）。
pub async fn email_reset_request(
    State(st): State<AppState>,
    Json(req): Json<crate::dto::EmailRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    st.auth.reset_request(&req.email).await?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /api/auth/email/reset-confirm —— 校验验证码后重置口令。
pub async fn email_reset_confirm(
    State(st): State<AppState>,
    Json(req): Json<crate::dto::EmailResetRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    st.auth
        .reset_confirm(&req.email, &req.code, &req.new_password)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

/// 学生端课程墙。全校学生打开首页都是同一份数据，缓存 15 秒 + 单飞，
/// 避免「上课铃响 5000 人一起刷新」把库打满。
pub async fn public_courses(
    State(st): State<AppState>,
    _user: CurrentUser,
    headers: axum::http::HeaderMap,
) -> Result<Response, ApiError> {
    let caches = st.caches.clone();
    let svc = st.courses.clone();
    let c = caches
        .course_list
        .get_or_load("all".to_string(), move || {
            let svc = svc.clone();
            async move {
                let list = svc.public_courses().await?;
                let items: Vec<CourseJson> = list.iter().map(CourseJson::from_summary).collect();
                let bytes = serde_json::to_vec(&json!({ "courses": items }))
                    .map_err(|e| ApiError(domain::error::DomainError::internal(e.to_string())))?;
                Ok::<CachedJson, ApiError>(CachedJson::new(bytes))
            }
        })
        .await?;
    let inm = headers
        .get(axum::http::header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok());
    Ok(cached_json_response(&c, inm))
}

pub async fn public_course(
    State(st): State<AppState>,
    _user: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<CourseJson>, ApiError> {
    let detail = st.courses.public_detail(&id).await?;
    Ok(Json(CourseJson::from_detail(&detail)))
}

pub async fn teacher_courses(
    State(st): State<AppState>,
    Teacher(account): Teacher,
) -> Result<Json<serde_json::Value>, ApiError> {
    let list = st.courses.my_courses(&account).await?;
    let can_create_course = if account.role == Role::Admin {
        false
    } else {
        st.school_memberships
            .require_course_creator(application::school_membership::SchoolActor {
                user_id: &account.id,
                is_platform_admin: false,
                is_teacher: true,
            })
            .await
            .is_ok()
    };
    let items: Vec<CourseJson> = list.iter().map(CourseJson::from_summary).collect();
    Ok(Json(
        json!({ "courses": items, "can_create_course": can_create_course }),
    ))
}

pub async fn delete_course(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // 先把文件逐个删掉（每个文件会判断是否还有其它记录复用同一份磁盘文件），
    // 再去数据库里事务清理讨论/点赞/作答/会话/课件/课时/文件记录与课程本身。
    let detail = st.courses.teacher_detail(&account, &id).await?;
    for f in &detail.files {
        st.uploads.delete(&account, &f.id).await?;
    }
    st.courses.delete_course(&account, &id).await?;
    st.caches.invalidate_course_list();
    st.caches.invalidate_course(&id).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn teacher_course(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
) -> Result<Json<CourseJson>, ApiError> {
    let detail = st.courses.teacher_detail(&account, &id).await?;
    Ok(Json(CourseJson::from_detail(&detail)))
}

pub async fn create_course(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Json(req): Json<CreateCourseRequest>,
) -> Result<Json<CourseJson>, ApiError> {
    // 课程创建权属于已审批的小管理员；平台大管理员没有课程身份，
    // 也不能通过直接调用接口绕过学校权限。
    st.school_memberships
        .require_course_creator(application::school_membership::SchoolActor {
            user_id: &account.id,
            is_platform_admin: account.role == Role::Admin,
            is_teacher: account.role == Role::Teacher,
        })
        .await?;
    let course = st
        .courses
        .create(
            &account,
            CreateCourseCommand {
                title: req.title,
                subject: req.subject,
                subtitle: req.subtitle,
                description: req.description,
                interactive_url: req.interactive_url,
            },
        )
        .await?;
    st.caches.invalidate_course_list();
    st.caches.invalidate_course(course.id.as_str()).await;
    Ok(Json(CourseJson::from_summary(
        &application::course::CourseSummary {
            course,
            file_count: 0,
            file_size: 0,
            stat: Default::default(),
        },
    )))
}

pub async fn update_course(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    Json(req): Json<UpdateCourseRequest>,
) -> Result<Json<CourseJson>, ApiError> {
    let course = st
        .courses
        .update(
            &account,
            &id,
            application::course::CourseUpdate {
                title: &req.title,
                subtitle: &req.subtitle,
                description: &req.description,
                interactive_url: req.interactive_url.as_deref(),
                visible: req.visible,
                subject: req.subject.as_deref(),
            },
        )
        .await?;
    st.caches.invalidate_course_list();
    st.caches.invalidate_course(course.id.as_str()).await;
    let detail = st
        .courses
        .teacher_detail(&account, course.id.as_str())
        .await?;
    Ok(Json(CourseJson::from_detail(&detail)))
}

/// 把 multipart 里可能被编码过的文件名还原成可读中文名。
/// 兼容三种写法：
/// 1) 原样（UTF-8 字节直接透传，最常见的现代浏览器行为）
/// 2) RFC 2047：`=?utf-8?B?56ys5LiJ6K++?=` 或 `=?utf-8?Q?...?=`
/// 3) RFC 5987：`UTF-8''%E7%AC%AC%E4%B8%89`（Chrome 对 filename* 的写法）
pub(crate) fn normalize_multipart_filename(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix("=?")
        .and_then(|s| s.strip_suffix("?="))
    {
        let parts: Vec<&str> = inner.split('?').collect();
        if parts.len() == 3 {
            let bytes = match parts[1].to_ascii_uppercase().as_str() {
                "B" => base64_decode(parts[2]),
                "Q" => Some(percent_decode(&parts[2].replace('_', " "))),
                _ => None,
            };
            if let Some(bytes) = bytes {
                if let Ok(s) = String::from_utf8(bytes) {
                    return s;
                }
            }
        }
        return trimmed.to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("utf-8''")
        .map(|_| trimmed.split_once("''").map(|(_, r)| r).unwrap_or(""))
    {
        if let Ok(s) = String::from_utf8(percent_decode(rest)) {
            return s;
        }
    }
    trimmed.to_string()
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hi = (b[i + 1] as char).to_digit(16);
            let lo = (b[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' | b'-' => Some(63),
            b'=' => None,
            _ => None,
        }
    }
    let cleaned: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(cleaned.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for c in cleaned {
        if c == b'=' {
            break;
        }
        let v = val(c)?;
        buf = (buf << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct UploadQuery {
    /// material（默认）/ plan
    #[serde(default)]
    pub category: String,
}

/// 上传：multipart/form-data，字段名 file；课程编号从路径拿。
/// `?category=plan` 时存成教案（学生不可见），默认 material 存成资料。
pub async fn upload_file(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(course_id): Path<String>,
    Query(q): Query<UploadQuery>,
    mut multipart: Multipart,
) -> Result<Json<FileJson>, ApiError> {
    let _upload_slot = st.upload_gate.clone().try_acquire_owned().map_err(|_| {
        ApiError(domain::error::DomainError::TooManyRequests(
            "上传任务过多，请稍后重试".into(),
        ))
    })?;
    let mut uploaded = None;
    while let Some(field) = multipart.next_field().await.map_err(|e| {
        ApiError(domain::error::DomainError::invalid(format!(
            "表单解析失败：{e}"
        )))
    })? {
        if field.name() != Some("file") {
            continue;
        }
        // 浏览器/客户端会把中文文件名编码成 RFC 2047（=?utf-8?B?...?=）
        // 或 RFC 5987（UTF-8''%E4%B8%AD...）形式，先还原成人类可读的文件名。
        let raw_name = field.file_name().unwrap_or("upload.bin");
        let file_name = normalize_multipart_filename(raw_name);
        let size_hint = field
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        if size_hint > st.max_upload_bytes as i64 {
            return Err(ApiError(domain::error::DomainError::invalid(
                "文件太大（上限 300MB）",
            )));
        }
        let stream = futures_util::stream::unfold(Some(field), |state| async move {
            let mut field = state?;
            match field.next().await {
                Some(Ok(chunk)) => Some((Ok(chunk), Some(field))),
                Some(Err(e)) => Some((
                    Err(domain::error::DomainError::invalid(format!(
                        "读取文件失败：{e}"
                    ))),
                    Some(field),
                )),
                None => None,
            }
        });
        let file = st
            .uploads
            .upload_stream(
                &account,
                course_id.clone(),
                file_name,
                size_hint,
                q.category.clone(),
                Box::pin(stream),
            )
            .await?;
        st.caches.invalidate_course(file.course_id.as_str()).await;
        st.caches.invalidate_course_list();
        uploaded = Some(FileJson::from_domain(&file));
        break;
    }
    uploaded
        .map(Json)
        .ok_or(ApiError(domain::error::DomainError::invalid(
            "没有收到文件（字段名应为 file）",
        )))
}

pub async fn toggle_file(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    Json(req): Json<ToggleFileRequest>,
) -> Result<Json<FileJson>, ApiError> {
    let file = st.uploads.set_visible(&account, &id, req.visible).await?;
    st.caches.invalidate_course(file.course_id.as_str()).await;
    Ok(Json(FileJson::from_domain(&file)))
}

/// 平台内保存导入 HTML 章节课件的源码。
pub async fn update_file_source(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    Json(req): Json<FileSourceRequest>,
) -> Result<Json<FileJson>, ApiError> {
    let file = st
        .uploads
        .update_html_source(&account, &id, req.content)
        .await?;
    st.caches.invalidate_course(file.course_id.as_str()).await;
    st.caches.invalidate_course_list();
    Ok(Json(FileJson::from_domain(&file)))
}

pub async fn delete_file(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let file = st.uploads.find_file(&id).await?;
    st.uploads.delete(&account, &id).await?;
    if let Some(f) = file {
        st.caches.invalidate_course(f.course_id.as_str()).await;
        st.caches.invalidate_course_list();
    }
    Ok(Json(json!({ "ok": true })))
}

fn serve(
    file: &domain::file::CourseFile,
    bytes: Vec<u8>,
    download: bool,
    cache_control: &'static str,
) -> Response {
    let mime = mime_guess::from_path(&file.original_name)
        .first_or_octet_stream()
        .to_string();
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_str(&mime)
                .unwrap_or(HeaderValue::from_static("application/octet-stream")),
        )
        .header(header::CONTENT_LENGTH, bytes.len())
        .header(
            header::CACHE_CONTROL,
            HeaderValue::from_static(cache_control),
        )
        .header(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
    // 教师上传的网页/SVG/XHTML 在一个「无同源权限」的沙箱里执行：
    // 脚本能跑、表单能提交，但读不到本站 localStorage / cookie，避免拿走登录态
    if needs_sandbox(file.kind, &mime) {
        builder = builder.header(
            "Content-Security-Policy",
            HeaderValue::from_static(SANDBOX_CSP),
        );
    }
    if download || needs_attachment(file.kind, &mime) {
        let encoded = percent_encoding_encode(&file.original_name);
        builder = builder.header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename*=UTF-8''{encoded}"),
        );
    }
    builder
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// 解析单段 `Range: bytes=a-b`；不合法就返回 None（按整文件发）
fn parse_range(raw: &str, total: u64) -> Option<(u64, u64)> {
    let spec = raw.trim().strip_prefix("bytes=")?;
    let (a, b) = spec.split_once('-')?;
    if total == 0 {
        return None;
    }
    let start: u64 = a.trim().parse().ok()?;
    let end = if b.trim().is_empty() {
        total - 1
    } else {
        b.trim().parse::<u64>().ok()?.min(total - 1)
    };
    if start > end || start >= total {
        return None;
    }
    Some((start, end))
}

/// 从磁盘流式下发：不把整个文件读进内存，支持 Range（视频可拖动进度条）。
async fn serve_path(
    file: &domain::file::CourseFile,
    path: std::path::PathBuf,
    download: bool,
    range: Option<String>,
    cache_control: &'static str,
) -> Response {
    let total = match tokio::fs::metadata(&path).await {
        Ok(m) => m.len(),
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let mime = mime_guess::from_path(&file.original_name)
        .first_or_octet_stream()
        .to_string();

    let mut builder = Response::builder()
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_str(&mime)
                .unwrap_or(HeaderValue::from_static("application/octet-stream")),
        )
        .header(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"))
        .header(
            header::CACHE_CONTROL,
            HeaderValue::from_static(cache_control),
        )
        .header(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
    if needs_sandbox(file.kind, &mime) {
        builder = builder.header(
            "Content-Security-Policy",
            HeaderValue::from_static(SANDBOX_CSP),
        );
    }
    if download || needs_attachment(file.kind, &mime) {
        let encoded = percent_encoding_encode(&file.original_name);
        builder = builder.header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename*=UTF-8''{encoded}"),
        );
    }

    let (start, end, partial) = match range.as_deref().and_then(|r| parse_range(r, total)) {
        Some((a, b)) => (a, b, true),
        None => (0, total.saturating_sub(1), false),
    };
    let len = end.saturating_sub(start) + 1;

    let mut f = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    if start > 0 && f.seek(SeekFrom::Start(start)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let body = Body::from_stream(ReaderStream::new(f.take(len)));

    let builder = if partial {
        builder
            .status(StatusCode::PARTIAL_CONTENT)
            .header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{total}"),
            )
            .header(header::CONTENT_LENGTH, len.to_string())
    } else {
        builder
            .status(StatusCode::OK)
            .header(header::CONTENT_LENGTH, total.to_string())
    };
    builder
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// 取文件并下发：能流式就流式，gzip 存的（文本类，本身不大）才整体解压
async fn send_file(
    st: &AppState,
    file_id: &str,
    view: FileView<'_>,
    download: bool,
    range: Option<String>,
) -> Result<Response, ApiError> {
    // 学生端 `no-store`：课件可能刚被隐藏，不能被中间缓存留住。
    // 教师端 `private`：允许浏览器缓存（大课件预览不用每次重下），但禁止共享缓存 ——
    // 教案/隐藏课件是私有内容，不能因为「知道 URL」就被代理缓存转给别人。
    let cache = match view {
        FileView::Student => "private, no-store",
        FileView::Staff(_) => "private, max-age=600",
    };
    let (file, path) = st.uploads.content_stream(file_id, view).await?;
    match path {
        Some(p) => Ok(serve_path(&file, p, download, range, cache).await),
        None => {
            let (file, bytes) = st.uploads.content(file_id, view).await?;
            Ok(serve(&file, bytes, download, cache))
        }
    }
}

/// 极简的 RFC 3986 百分号编码（只用于 Content-Disposition 的中文文件名）。
fn percent_encoding_encode(raw: &str) -> String {
    let mut out = String::new();
    for b in raw.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 文件直链鉴权：优先 Authorization: Bearer，其次登录时下发的 HttpOnly cookie。
/// cookie 只用于只读文件；所有写接口仍必须带 Bearer。
async fn require_file_login(
    st: &AppState,
    headers: &axum::http::HeaderMap,
) -> Result<(), ApiError> {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let cookie = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.split(';')
                .filter_map(|p| p.trim().strip_prefix("cs_session="))
                .next()
        })
        .filter(|v| !v.is_empty());
    let token = bearer
        .or(cookie)
        .ok_or(ApiError(domain::error::DomainError::Unauthorized))?;
    st.auth.current(token).await.map_err(ApiError)?;
    Ok(())
}

/// 页面入口服务端鉴权：只认登录时下发的 HttpOnly `cs_session`，并校验页面角色。
/// 浏览器地址栏导航不会带 Bearer，未登录/失效/角色不匹配时页面 HTML 都不下发。
async fn require_page_role(
    st: &AppState,
    headers: &axum::http::HeaderMap,
    allowed: impl FnOnce(Role) -> bool,
) -> Option<domain::user::TeacherAccount> {
    let token = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.split(';')
                .filter_map(|p| p.trim().strip_prefix("cs_session="))
                .next()
        })
        .filter(|v| !v.is_empty())?;
    let account = st.auth.current(token).await.ok()?;
    allowed(account.role).then_some(account)
}

/// 学生可见的文件内容（inline）。
pub async fn file_raw(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<Response, ApiError> {
    require_file_login(&st, &headers).await?;
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    send_file(&st, &id, FileView::Student, false, range).await
}

/// 下载（attachment）。
pub async fn file_download(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<Response, ApiError> {
    require_file_login(&st, &headers).await?;
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    send_file(&st, &id, FileView::Student, true, range).await
}

/// 教师端预览自己隐藏的课件（带 token）。
pub async fn teacher_file_raw(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<Response, ApiError> {
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    send_file(&st, &id, FileView::Staff(&account), false, range).await
}

/// 教师下载教案/隐藏文件：学生用的 /api/files/:id/download 只放行 visible，
/// 教案必须走这条带鉴权的下载。
pub async fn teacher_file_download(
    State(st): State<AppState>,
    Teacher(account): Teacher,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<Response, ApiError> {
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    send_file(&st, &id, FileView::Staff(&account), true, range).await
}

pub async fn page_student(State(st): State<AppState>, headers: axum::http::HeaderMap) -> Response {
    if require_page_role(&st, &headers, |role| role == Role::Student)
        .await
        .is_none()
    {
        return axum::response::Redirect::to(
            "/login?next=%2Fstudent&reason=student_login_required",
        )
        .into_response();
    }
    serve_page("student.html", &headers).await
}

pub async fn page_teacher(State(st): State<AppState>, headers: axum::http::HeaderMap) -> Response {
    if require_page_role(&st, &headers, |role| role.can_manage_courses())
        .await
        .is_none()
    {
        return axum::response::Redirect::to("/login?next=%2Fteacher&reason=login_required")
            .into_response();
    }
    serve_page("teacher.html", &headers).await
}

/// 教师编程题库工作台：页面只做入口鉴权，题目权限仍由 API 的 Teacher 提取器与能力校验决定。
pub async fn page_programming(
    State(st): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    let Some(account) = require_page_role(&st, &headers, |role| role.can_manage_courses()).await
    else {
        return axum::response::Redirect::to("/login?next=%2Fprogramming&reason=login_required")
            .into_response();
    };
    match st
        .platform_capabilities
        .has_programming_access(account.id.as_str())
        .await
    {
        Ok(true) => serve_page("programming.html", &headers).await,
        Ok(false) | Err(_) => {
            axum::response::Redirect::to("/teacher?reason=programming_capability_required")
                .into_response()
        }
    }
}

/// 管理员端复用教师控制台：同一份 HTML，前端按 role=ADMIN 显示管理员面板。
pub async fn page_admin(State(st): State<AppState>, headers: axum::http::HeaderMap) -> Response {
    if require_page_role(&st, &headers, |role| role == Role::Admin)
        .await
        .is_none()
    {
        return axum::response::Redirect::to("/login?next=%2Fadmin&reason=login_required")
            .into_response();
    }
    serve_page("teacher.html", &headers).await
}

/// 学校管理独立页面：页面只做登录鉴权，是否为平台主管理员由前端 `/api/auth/me`
/// 判断，真正的权限仍由后端用例按 is_platform_admin 校验。
pub async fn page_schools(State(st): State<AppState>, headers: axum::http::HeaderMap) -> Response {
    if require_page_role(&st, &headers, |role| {
        matches!(role, Role::Teacher | Role::Admin)
    })
    .await
    .is_none()
    {
        return axum::response::Redirect::to("/login?next=%2Fschools&reason=login_required")
            .into_response();
    }
    serve_page("schools.html", &headers).await
}

pub async fn page_login(headers: axum::http::HeaderMap) -> Response {
    serve_page("login.html", &headers).await
}

/// 旧平台首页兼容入口：不再渲染门户，统一回到登录页。
pub async fn page_platform() -> Response {
    axum::response::Redirect::to("/login").into_response()
}

/// 静态页 gzip 缓存：key = 文件名，value = (修改时间, 压缩后字节)。
/// 页面一百多 KB，每次请求现压要 4ms 左右；5000 人一起刷新就是 20 秒 CPU。
/// 压缩一次放内存，之后只做内存拷贝。
type GzipCache =
    std::sync::Mutex<std::collections::HashMap<String, (u64, std::sync::Arc<Vec<u8>>)>>;
fn page_gzip_cache() -> &'static GzipCache {
    static CACHE: std::sync::OnceLock<GzipCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn gzip_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(6));
    enc.write_all(raw).ok()?;
    enc.finish().ok()
}

fn accepts_gzip(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_ascii_lowercase().contains("gzip"))
        .unwrap_or(false)
}

/// 页面本身一百多 KB，5000 人同时刷新很费带宽与 CPU。
/// 用「文件长度 + 修改时间」当 ETag，客户端下次带 If-None-Match 就回 304 空体；
/// 支持 gzip 的客户端直接发预压缩好的字节。
async fn serve_page(name: &str, headers: &axum::http::HeaderMap) -> Response {
    let dir = std::env::var("STATIC_DIR").unwrap_or_else(|_| "static".to_string());
    let path = std::path::Path::new(&dir).join(name);
    let meta = match tokio::fs::metadata(&path).await {
        Ok(m) => m,
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                format!("找不到页面 {name}（确认 static 目录存在）"),
            )
                .into_response()
        }
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let etag = format!("W/\"{}-{mtime}\"", meta.len());
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|v| v == etag)
        .unwrap_or(false)
    {
        return (
            StatusCode::NOT_MODIFIED,
            [(
                header::ETAG,
                HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("")),
            )],
        )
            .into_response();
    }
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            // 取（或现压一次）gzip 字节；文件改了（mtime 变）会重新压
            let compressed = {
                let mut c = page_gzip_cache().lock().unwrap_or_else(|e| e.into_inner());
                match c.get(name) {
                    Some((m, b)) if *m == mtime => Some(b.clone()),
                    _ => {
                        let b = gzip_bytes(&bytes).map(std::sync::Arc::new);
                        if let Some(ref b) = b {
                            c.insert(name.to_string(), (mtime, b.clone()));
                        }
                        b
                    }
                }
            };
            let (body, enc) = match (accepts_gzip(headers), compressed) {
                (true, Some(g)) => (Body::from(g.as_ref().clone()), Some("gzip")),
                _ => (Body::from(bytes), None),
            };
            let mut builder = Response::builder()
                .status(StatusCode::OK)
                .header(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/html; charset=utf-8"),
                )
                .header(
                    header::ETAG,
                    HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("")),
                )
                .header(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"))
                // 纵深防御：课件富文本里即使混进外链 iframe / object / base / 表单外发，
                // 也只会被限制在同源。故意不加 script-src/default-src，避免打到页面内联脚本与历史外链资源。
                // `frame-ancestors 'none'` 是防点击劫持：别人用 iframe 套住登录后的教师页，
                // 就能让老师在自己的界面上点到别处去。frame-src 只管本页嵌谁，管不了谁嵌本页。
                .header(
                    CSP_HEADER,
                    HeaderValue::from_static(
                        "frame-ancestors 'none'; frame-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'",
                    ),
                )
                // 老浏览器不支持 CSP frame-ancestors，补一层 X-Frame-Options。
                .header(
                    header::X_FRAME_OPTIONS,
                    HeaderValue::from_static("DENY"),
                )
                .header(
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                );
            if let Some(e) = enc {
                builder = builder.header(header::CONTENT_ENCODING, HeaderValue::from_static(e));
            }
            builder
                .body(body)
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(_) => (
            StatusCode::NOT_FOUND,
            format!("找不到页面 {name}（确认 static 目录存在）"),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod health_tests {
    use super::health_payload;

    #[test]
    fn public_health_does_not_expose_runtime_metrics() {
        let body = health_payload(true);
        assert_eq!(body["ok"], true);
        assert_eq!(body["database"], "ready");
        assert!(body.get("cache").is_none());
        assert!(body.get("redis").is_none());
        assert_eq!(health_payload(false)["database"], "unavailable");
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;

    #[test]
    fn uploaded_html_requires_sandbox() {
        assert!(needs_sandbox(domain::file::FileKind::Html, "text/html"));
    }

    #[test]
    fn svg_requires_sandbox() {
        assert!(needs_sandbox(
            domain::file::FileKind::Image,
            "image/svg+xml"
        ));
    }

    #[test]
    fn executable_types_are_not_inline() {
        assert!(!is_safe_inline("text/html"));
        assert!(!is_safe_inline("application/javascript"));
        assert!(!is_safe_inline("image/svg+xml"));
    }
}
