use axum::body::Body;
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::Router;
use std::time::Duration;
use tower::limit::ConcurrencyLimitLayer;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;

use crate::account_closure_handlers;
use crate::ai_handlers;
use crate::certificate_handlers;
use crate::exam_handlers;
use crate::gomoku_handlers;
use crate::grade_handlers;
use crate::handlers;
use crate::intern_request_handlers;
use crate::login_ip_whitelist_handlers;
use crate::network_handlers;
use crate::oj_mapping_handlers;
use crate::origin_guard;
use crate::pptx_handlers;
use crate::programming_handlers;
use crate::ratelimit::{FailureGate, RateLimiter};
use crate::schedule_handlers;
use crate::school_handlers;
use crate::session_handlers;
use crate::state::AppState;
use crate::student_handlers;
use crate::suggestion_handlers;
use crate::teacher_ai_handlers;
use crate::teaching_handlers;
use crate::theme_handlers;
use crate::transfer_handlers;
use crate::wrong_question_handlers;

pub fn build(state: AppState, request_timeout_secs: u64, max_concurrency: usize) -> Router {
    let static_dir = (*state.static_dir).clone();

    // 限流只拦“写入”：注册严限，登录按 IP 放宽（防爆破交给账号维度的 5 次锁号），
    // 匿名作答/讨论宽限（防刷屏）。文件 raw/download、GET 浏览与 live 轮询完全不限。
    let strict = RateLimiter::new(10, std::time::Duration::from_secs(60));
    // 登录限流：默认每个 IP 每分钟 60 次；获批的学校出口 IP 由白名单豁免。
    // 真正防爆破在 AuthService::login（同一账号连续错 5 次锁 15 分钟）和 login_fail 失败门。
    let login = RateLimiter::with_allowlist(
        60,
        std::time::Duration::from_secs(60),
        state.login_ip_allowlist.clone(),
    );
    let anon_write = RateLimiter::new(120, std::time::Duration::from_secs(60));
    // 教师/管理员写接口：登录后仍需限流，防被窃 token 后批量刷写
    let staff_write = RateLimiter::new(120, std::time::Duration::from_secs(60));
    // 同一 IP 15 分钟内登录失败 20 次就暂时封禁，防“一个弱口令扫大量账号”的口令喷洒。
    let login_fail = FailureGate::with_allowlist(
        20,
        std::time::Duration::from_secs(15 * 60),
        state.login_ip_allowlist.clone(),
    );
    let login_fail_layer = axum::middleware::from_fn({
        let gate = login_fail.clone();
        move |req: axum::http::Request<axum::body::Body>, next: axum::middleware::Next| {
            let gate = gate.clone();
            async move {
                let ip = gate.client_ip(&req);
                if gate.is_blocked(ip) {
                    return crate::ratelimit::too_many_login_attempts();
                }
                let resp = next.run(req).await;
                if resp.status() == StatusCode::UNAUTHORIZED {
                    gate.record(ip);
                }
                resp
            }
        }
    });
    let strict_layer = axum::middleware::from_fn({
        let l = strict.clone();
        move |req, next| {
            let l = l.clone();
            async move { l.check(req, next).await }
        }
    });
    let login_layer = axum::middleware::from_fn({
        let l = login.clone();
        move |req, next| {
            let l = l.clone();
            async move { l.check(req, next).await }
        }
    });
    let write_layer = axum::middleware::from_fn({
        let l = anon_write.clone();
        move |req, next| {
            let l = l.clone();
            async move { l.check(req, next).await }
        }
    });
    let staff_write_layer = axum::middleware::from_fn({
        let l = staff_write.clone();
        move |req: axum::http::Request<axum::body::Body>, next: axum::middleware::Next| {
            let l = l.clone();
            async move {
                if is_staff_write(req.uri().path(), req.method()) {
                    l.check(req, next).await
                } else {
                    next.run(req).await
                }
            }
        }
    });

    let api = Router::new()
        .route("/api/health", get(handlers::health))
        .route(
            "/api/account/closure-request",
            post(account_closure_handlers::request).layer(write_layer.clone()),
        )
        .route(
            "/api/account/closure-requests",
            get(account_closure_handlers::my_requests),
        )
        .route(
            "/api/account/intern-request",
            post(intern_request_handlers::request).layer(write_layer.clone()),
        )
        .route(
            "/api/account/intern-requests",
            get(intern_request_handlers::my_requests),
        )
        .route(
            "/api/admin/intern-requests",
            get(intern_request_handlers::list),
        )
        .route(
            "/api/admin/intern-requests/:id/review",
            post(intern_request_handlers::review).layer(write_layer.clone()),
        )
        .route(
            "/api/admin/account-closures",
            get(account_closure_handlers::list),
        )
        .route(
            "/api/admin/account-closures/:id/review",
            post(account_closure_handlers::review).layer(write_layer.clone()),
        )
        .route(
            "/api/admin/account-closures/retry-files",
            post(account_closure_handlers::retry_file_cleanup).layer(staff_write_layer.clone()),
        )
        .route(
            "/api/admin/accounts/:user_id/closure-preview",
            get(account_closure_handlers::preview),
        )
        .route(
            "/api/admin/accounts/:user_id/close",
            post(account_closure_handlers::close_directly).layer(write_layer.clone()),
        )
        // ---- 登录页公开学校目录（无鉴权，仅 active 学校编号与名称）----
        .route(
            "/api/auth/schools",
            get(school_handlers::public_login_schools),
        )
        // ---- 学校租户与成员（建校/入校仅平台主管理员；角色授权按目标校判定）----
        .route("/api/schools", get(school_handlers::list_schools))
        .route(
            "/api/schools",
            post(school_handlers::create_school).layer(write_layer.clone()),
        )
        .route(
            "/api/schools/:school_id/members",
            post(school_handlers::add_member).layer(write_layer.clone()),
        )
        .route(
            "/api/schools/:school_id/capabilities",
            get(school_handlers::list_school_capabilities),
        )
        .route(
            "/api/admin/schools/:school_id/capabilities",
            post(school_handlers::set_school_capability).layer(write_layer.clone()),
        )
        .route(
            "/api/schools/:school_id/members",
            get(school_handlers::list_members),
        )
        .route(
            "/api/schools/:school_id/members/:user_id/roles",
            get(school_handlers::member_roles),
        )
        .route(
            "/api/schools/:school_id/members/:user_id/roles",
            post(school_handlers::change_role).layer(write_layer.clone()),
        )
        .route(
            "/api/schools/my-teacher-schools",
            get(school_handlers::my_teacher_schools),
        )
        .route(
            "/api/schools/my-subject-applications",
            get(school_handlers::my_subjects),
        )
        .route(
            "/api/schools/:school_id/subject-applications",
            get(school_handlers::school_subject_applications)
                .post(school_handlers::apply_subject)
                .layer(write_layer.clone()),
        )
        .route(
            "/api/schools/:school_id/subject-applications/:application_id/review",
            post(school_handlers::review_school_subject).layer(write_layer.clone()),
        )
        .route(
            "/api/schools/:school_id/teachers/:teacher_id/subjects",
            get(school_handlers::get_school_teacher_subjects)
                .put(school_handlers::set_school_teacher_subject)
                .layer(write_layer.clone()),
        )
        .route(
            "/api/schools/my-school-admin-schools",
            get(school_handlers::my_admin_schools),
        )
        .route(
            "/api/schools/my-school-admin-applications",
            get(school_handlers::my_school_admin_applications),
        )
        .route(
            "/api/schools/:school_id/school-admin-applications",
            post(school_handlers::apply_school_admin).layer(write_layer.clone()),
        )
        .route(
            "/api/admin/school-admin-applications",
            get(school_handlers::list_school_admin_applications),
        )
        .route(
            "/api/admin/school-admin-applications/:application_id/review",
            post(school_handlers::review_school_admin_application).layer(write_layer.clone()),
        )
        // ---- 登录 IP 白名单：小管理员申请、大管理员审批/直加/移除 ----
        .route(
            "/api/schools/:school_id/login-ip-whitelist",
            get(login_ip_whitelist_handlers::list_for_school),
        )
        .route(
            "/api/schools/:school_id/login-ip-whitelist-applications",
            post(login_ip_whitelist_handlers::apply).layer(write_layer.clone()),
        )
        .route(
            "/api/admin/login-ip-whitelist",
            get(login_ip_whitelist_handlers::admin_list),
        )
        .route(
            "/api/admin/login-ip-whitelist-applications/:entry_id/review",
            post(login_ip_whitelist_handlers::admin_review).layer(write_layer.clone()),
        )
        .route(
            "/api/admin/schools/:school_id/login-ip-whitelist",
            post(login_ip_whitelist_handlers::admin_direct_add).layer(write_layer.clone()),
        )
        .route(
            "/api/admin/login-ip-whitelist/:entry_id",
            delete(login_ip_whitelist_handlers::admin_remove).layer(write_layer.clone()),
        )
        .route(
            "/api/admin/student-roster-identities",
            post(programming_handlers::map_roster_identity),
        )
        .route(
            "/api/admin/student-roster-identities/:student_id",
            delete(programming_handlers::unmap_roster_identity),
        )
        .route(
            "/api/teacher/programming/problems/:id/course-assignments/:course_id",
            delete(programming_handlers::unassign_from_course),
        )
        .route(
            "/api/teacher/programming/problems/:id/course-assignments",
            get(programming_handlers::list_course_assignments)
                .post(programming_handlers::assign_to_course),
        )
        .route(
            "/api/student/programming/problems",
            get(programming_handlers::student_list),
        )
        .route(
            "/api/student/programming/problems/:id/samples",
            get(programming_handlers::student_samples),
        )
        .route(
            "/api/student/programming/problems/:id/ai-analysis",
            post(programming_handlers::student_ai_analysis).layer(write_layer.clone()),
        )
        .route(
            "/api/student/programming/submissions",
            post(programming_handlers::submit_practice),
        )
        .route(
            "/api/student/programming/submissions/:id",
            get(programming_handlers::student_submission),
        )
        .route(
            "/api/teacher/programming/problems",
            get(programming_handlers::list_mine).post(programming_handlers::create),
        )
        .route(
            "/api/teacher/programming/problems/:id",
            get(programming_handlers::detail)
                .put(programming_handlers::update)
                .delete(programming_handlers::archive),
        )
        .route(
            "/api/teacher/programming/problems/:id/test-cases",
            get(programming_handlers::list_test_cases)
                .put(programming_handlers::replace_test_cases),
        )
        .route(
            "/api/auth/register",
            post(handlers::register).layer(strict_layer.clone()),
        )
        .route(
            "/api/auth/login",
            post(handlers::login)
                .layer(login_fail_layer.clone())
                .layer(login_layer.clone()),
        )
        .route("/api/auth/me", get(handlers::me))
        .route("/api/auth/logout", post(handlers::logout))
        // ---- 登录设备管理：本人列表 / 远程下线 / 信任设备；管理员全局视图 ----
        .route("/api/me/sessions", get(session_handlers::list_my_sessions))
        .route(
            "/api/me/sessions/revoke-others",
            post(session_handlers::revoke_other_sessions).layer(write_layer.clone()),
        )
        .route(
            "/api/me/sessions/:sid",
            delete(session_handlers::revoke_my_session).layer(write_layer.clone()),
        )
        .route(
            "/api/me/sessions/:sid/trust",
            post(session_handlers::trust_my_session).layer(write_layer.clone()),
        )
        .route(
            "/api/schools/:school_id/sessions",
            get(session_handlers::school_list_sessions),
        )
        .route(
            "/api/schools/:school_id/sessions/:sid",
            delete(session_handlers::school_revoke_session).layer(write_layer.clone()),
        )
        .route(
            "/api/admin/sessions",
            get(session_handlers::admin_list_sessions),
        )
        .route(
            "/api/admin/sessions/:sid",
            delete(session_handlers::admin_revoke_session),
        )
        .route(
            "/api/auth/change-password",
            post(handlers::change_password).layer(strict_layer.clone()),
        )
        .route(
            "/api/auth/email/bind-request",
            post(handlers::email_bind_request),
        )
        .route(
            "/api/auth/email/bind-confirm",
            post(handlers::email_bind_confirm),
        )
        .route(
            "/api/auth/email/reset-request",
            post(handlers::email_reset_request).layer(strict_layer.clone()),
        )
        .route(
            "/api/auth/email/reset-confirm",
            post(handlers::email_reset_confirm).layer(strict_layer.clone()),
        )
        // ---- 小管理员：本校教师注册审批 ----
        .route(
            "/api/schools/:school_id/teachers/pending",
            get(handlers::school_pending_teachers),
        )
        .route(
            "/api/schools/:school_id/teachers/:id/approve",
            post(handlers::school_approve_teacher),
        )
        .route(
            "/api/schools/:school_id/teachers/:id/reject",
            post(handlers::school_reject_teacher),
        )
        // ---- 管理员：教师注册审批 ----
        .route(
            "/api/admin/teachers/pending",
            get(handlers::admin_pending_teachers),
        )
        .route(
            "/api/admin/teachers/:id/approve",
            post(handlers::admin_approve_teacher),
        )
        .route(
            "/api/admin/teachers/:id/reject",
            post(handlers::admin_reject_teacher),
        )
        .route(
            "/api/auth/my-platform-capabilities",
            get(handlers::my_platform_capabilities),
        )
        .route(
            "/api/admin/platform-capabilities",
            get(handlers::admin_capability_catalog),
        )
        .route(
            "/api/admin/teachers/:id/oj-identity",
            get(handlers::admin_teacher_oj_identity).put(handlers::admin_set_teacher_oj_identity),
        )
        .route(
            "/api/admin/teachers/:id/platform-capabilities",
            get(handlers::admin_teacher_capabilities),
        )
        .route(
            "/api/admin/teachers/:id/platform-capabilities/:key",
            put(handlers::admin_set_teacher_capability),
        )
        .route(
            "/api/admin/teachers/:id/subject-qualifications",
            post(handlers::admin_set_teacher_subject),
        )
        .route("/api/courses", get(handlers::public_courses))
        .route("/api/courses/:id", get(handlers::public_course))
        .route("/api/teacher/courses", get(handlers::teacher_courses))
        .route("/api/teacher/courses", post(handlers::create_course))
        // 教师课表：Excel/图片上传、手动补节次、原图预览
        .route(
            "/api/teacher/schedule",
            get(schedule_handlers::get_schedule)
                .put(schedule_handlers::save_schedule)
                .delete(schedule_handlers::delete_schedule),
        )
        .route(
            "/api/teacher/schedule/upload",
            post(schedule_handlers::upload_schedule)
                .layer(axum::extract::DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .route(
            "/api/teacher/schedule/raw",
            get(schedule_handlers::schedule_raw),
        )
        // 教师证书库：图片/PDF 上传、分类、下载
        .route(
            "/api/teacher/certificates",
            get(certificate_handlers::list_certificates),
        )
        .route(
            "/api/teacher/certificates/upload",
            post(certificate_handlers::upload_certificate)
                .layer(axum::extract::DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .route(
            "/api/teacher/certificates/:id",
            patch(certificate_handlers::update_certificate)
                .delete(certificate_handlers::delete_certificate),
        )
        .route(
            "/api/teacher/certificates/:id/raw",
            get(certificate_handlers::certificate_raw),
        )
        // 教师端个性化设计：背景、主题色、按钮颜色、自定义按键图片
        .route(
            "/api/teacher/theme",
            get(theme_handlers::get_theme).delete(theme_handlers::delete_theme),
        )
        .route(
            "/api/teacher/theme/upload",
            post(theme_handlers::upload_theme)
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/api/teacher/theme/settings",
            put(theme_handlers::update_theme_settings),
        )
        .route(
            "/api/teacher/theme/key-image",
            post(theme_handlers::upload_key_image)
                .layer(axum::extract::DefaultBodyLimit::max(4 * 1024 * 1024))
                .delete(theme_handlers::remove_key_image),
        )
        .route(
            "/api/teacher/theme/background",
            delete(theme_handlers::remove_background),
        )
        .route("/api/teacher/theme/raw", get(theme_handlers::theme_raw))
        .route(
            "/api/teacher/theme/key/raw",
            get(theme_handlers::key_image_raw),
        )
        // 教师建议：教师提交给管理员；管理员查看/标记处理
        .route(
            "/api/teacher/suggestions",
            get(suggestion_handlers::list_my_suggestions)
                .post(suggestion_handlers::submit_suggestion)
                .layer(write_layer.clone()),
        )
        .route(
            "/api/schools/:school_id/suggestions",
            get(suggestion_handlers::school_list_suggestions),
        )
        .route(
            "/api/schools/:school_id/suggestions/unread-count",
            get(suggestion_handlers::school_unread_suggestions),
        )
        .route(
            "/api/schools/:school_id/suggestions/:id/status",
            post(suggestion_handlers::school_set_suggestion_status)
                .layer(staff_write_layer.clone()),
        )
        .route(
            "/api/admin/suggestions/unread-count",
            get(suggestion_handlers::admin_unread_suggestions),
        )
        .route(
            "/api/admin/suggestions",
            get(suggestion_handlers::admin_list_suggestions),
        )
        .route(
            "/api/admin/suggestions/:id/status",
            post(suggestion_handlers::admin_set_suggestion_status).layer(staff_write_layer.clone()),
        )
        .route(
            "/api/teacher/courses/:id",
            get(handlers::teacher_course)
                .patch(handlers::update_course)
                .delete(handlers::delete_course),
        )
        // axum 默认请求体上限只有 2MB：上传按 300MB+开销放宽，页面课件 JSON 按 2MB 内容+开销放宽
        .route(
            "/api/teacher/courses/:id/files",
            post(handlers::upload_file)
                .layer(axum::extract::DefaultBodyLimit::max(320 * 1024 * 1024)),
        )
        // ---- 课时 / 课件制作 / 上课 ----
        .route(
            "/api/teacher/courses/:id/lessons",
            get(teaching_handlers::list_lessons).post(teaching_handlers::create_lesson),
        )
        .route(
            "/api/teacher/lessons/:id",
            patch(teaching_handlers::update_lesson),
        )
        .route(
            "/api/teacher/lessons/:id",
            delete(teaching_handlers::delete_lesson),
        )
        .route(
            "/api/teacher/lessons/:id/move",
            post(teaching_handlers::move_lesson),
        )
        .route(
            "/api/teacher/courses/:id/materials",
            get(teaching_handlers::list_materials),
        )
        .route(
            "/api/teacher/courses/:id/pages",
            post(teaching_handlers::create_page)
                .layer(axum::extract::DefaultBodyLimit::max(4 * 1024 * 1024)),
        )
        // PPTX 导入：只解析不落库，教师确认后再走保存；32MB 上限 + 表单开销
        .route(
            "/api/teacher/courses/:id/pptx-import",
            post(pptx_handlers::import_pptx)
                .layer(axum::extract::DefaultBodyLimit::max(36 * 1024 * 1024)),
        )
        .route(
            "/api/teacher/courses/:id/materials/by-file",
            post(teaching_handlers::attach_file),
        )
        .route(
            "/api/teacher/materials/:id",
            patch(teaching_handlers::update_material)
                .layer(axum::extract::DefaultBodyLimit::max(4 * 1024 * 1024)),
        )
        .route(
            "/api/teacher/materials/:id",
            delete(teaching_handlers::delete_material),
        )
        .route(
            "/api/teacher/materials/:id/move",
            post(teaching_handlers::move_material),
        )
        .route(
            "/api/teacher/materials/:id/visible",
            patch(teaching_handlers::toggle_material),
        )
        .route(
            "/api/teacher/courses/:id/sessions",
            post(teaching_handlers::start_session),
        )
        .route(
            "/api/teacher/courses/:id/live",
            get(teaching_handlers::teacher_live),
        )
        .route(
            "/api/teacher/sessions/:id",
            patch(teaching_handlers::goto_material),
        )
        .route(
            "/api/teacher/sessions/:id",
            delete(teaching_handlers::end_session),
        )
        // ---- 学生端：课时与上课跟随 ----
        .route(
            "/api/courses/:id/lessons",
            get(teaching_handlers::public_lessons),
        )
        // 学生端唯一的轮询入口：投屏 + 讨论区一次拿，内容没变只回 unchanged
        .route(
            "/api/courses/:id/follow",
            get(teaching_handlers::public_follow),
        )
        .route("/api/courses/:id/live", get(teaching_handlers::public_live))
        // ---- 课堂课件作答：学生提交 / 教师统计 ----
        .route(
            "/api/courses/:id/materials/:mid/answers",
            post(teaching_handlers::submit_answers).layer(write_layer.clone()),
        )
        // 学生复习时回显自己填过的答案（只读，不加写限流）
        .route(
            "/api/courses/:id/materials/:mid/my-answers",
            get(teaching_handlers::my_answers),
        )
        // 第五章五子棋：平台账号配对、邀请应答与共享棋局，身份均取自登录会话
        .route(
            "/api/courses/:id/materials/:mid/gomoku/state",
            get(gomoku_handlers::state),
        )
        .route(
            "/api/courses/:id/materials/:mid/gomoku/invite",
            post(gomoku_handlers::invite).layer(write_layer.clone()),
        )
        .route(
            "/api/courses/:id/materials/:mid/gomoku/respond",
            post(gomoku_handlers::respond).layer(write_layer.clone()),
        )
        .route(
            "/api/courses/:id/materials/:mid/gomoku/move",
            post(gomoku_handlers::move_piece).layer(write_layer.clone()),
        )
        // 学生自己的班级排名进退步（只读，只回本人名次）
        .route(
            "/api/courses/:id/my-growth",
            get(teaching_handlers::my_growth),
        )
        // 错题本：学生查看/移除/自主录入（考试与课件判错自动入本）
        .route(
            "/api/wrong-questions",
            get(wrong_question_handlers::list)
                .post(wrong_question_handlers::add)
                .layer(write_layer.clone()),
        )
        .route(
            "/api/wrong-questions/:id",
            delete(wrong_question_handlers::remove).layer(write_layer.clone()),
        )
        .route(
            "/api/wrong-questions/:id/ai-analysis",
            post(wrong_question_handlers::ai_analysis).layer(write_layer.clone()),
        )
        // 成绩台账：学生本人各次成绩、名次与进退步（只读）
        .route("/api/my-grades", get(grade_handlers::my_grades))
        // ---- AI 解题分析：管理员配置接口 / 学生按题取分析 ----
        .route("/api/ai/status", get(ai_handlers::ai_status))
        .route("/api/ai/my-school", get(ai_handlers::my_school_ai_scope))
        // ---- 学校级 AI：仅小管理员维护，教师按学校开关生成试卷题目 ----
        .route(
            "/api/schools/:school_id/ai-config",
            get(ai_handlers::school_admin_get_ai_config)
                .put(ai_handlers::school_admin_save_ai_config)
                .layer(write_layer.clone()),
        )
        .route(
            "/api/schools/:school_id/ai-config/test",
            post(ai_handlers::school_admin_test_ai_config).layer(write_layer.clone()),
        )
        .route(
            "/api/teacher/courses/:id/exams/generate-questions",
            post(ai_handlers::teacher_generate_exam_questions).layer(write_layer.clone()),
        )
        .route(
            "/api/admin/ai-config",
            get(ai_handlers::admin_get_ai_config).put(ai_handlers::admin_save_ai_config),
        )
        .route(
            "/api/admin/ai-config/test",
            post(ai_handlers::admin_test_ai_config),
        )
        .route(
            "/api/courses/:id/materials/:mid/ai-analysis",
            post(ai_handlers::ai_analyze).layer(write_layer.clone()),
        )
        // ---- 教师课件 AI 助手：个人外部 AI / 本地 Agent ----
        .route(
            "/api/teacher/ai/overview",
            get(teacher_ai_handlers::overview),
        )
        .route(
            "/api/teacher/ai/config",
            get(teacher_ai_handlers::get_config)
                .put(teacher_ai_handlers::save_config)
                .layer(write_layer.clone()),
        )
        .route(
            "/api/teacher/ai/config/test",
            post(teacher_ai_handlers::test_config).layer(write_layer.clone()),
        )
        .route(
            "/api/teacher/ai/assist",
            post(teacher_ai_handlers::assist).layer(write_layer.clone()),
        )
        // ---- 上网控制：教师配置 + 设备侧 Agent 轮询策略 ----
        .route(
            "/api/teacher/network/overview",
            get(network_handlers::overview),
        )
        .route(
            "/api/teacher/network/config",
            get(network_handlers::get_config).put(network_handlers::save_config),
        )
        .route(
            "/api/teacher/network/rules",
            get(network_handlers::list_rules).post(network_handlers::create_rules),
        )
        .route(
            "/api/teacher/network/rules/:id/revoke",
            post(network_handlers::revoke_rule),
        )
        // 设备侧只读入口：交换机/路由器 Agent 用设备密钥拉取，不是教师会话
        .route("/api/network/policy", get(network_handlers::device_policy))
        // ---- 考试：教师设置 / 试卷识别 / 成绩；学生列表 / 开考 / 交卷 / 查分 ----
        .route(
            "/api/teacher/courses/:id/exams",
            get(exam_handlers::list_exams).post(exam_handlers::create_exam),
        )
        .route(
            "/api/teacher/courses/:id/exams/parse-paper",
            post(exam_handlers::parse_paper),
        )
        .route(
            "/api/teacher/exams/:id",
            patch(exam_handlers::update_exam).delete(exam_handlers::delete_exam),
        )
        .route(
            "/api/teacher/exams/:id/submissions",
            get(exam_handlers::exam_submissions),
        )
        .route(
            "/api/teacher/exams/:id/ai-analysis",
            post(exam_handlers::teacher_exam_ai_analysis).layer(write_layer.clone()),
        )
        .route(
            "/api/teacher/exams/:id/submissions/:sid/ai-analysis",
            post(exam_handlers::teacher_submission_ai_analysis).layer(write_layer.clone()),
        )
        .route("/api/courses/:id/exams", get(exam_handlers::student_exams))
        .route(
            "/api/courses/:id/exams/:eid/start",
            post(exam_handlers::start_exam).layer(write_layer.clone()),
        )
        .route(
            "/api/courses/:id/exams/:eid/submit",
            post(exam_handlers::submit_exam).layer(write_layer.clone()),
        )
        .route(
            "/api/courses/:id/exams/:eid/ai-analysis",
            post(exam_handlers::student_exam_ai_analysis).layer(write_layer.clone()),
        )
        .route(
            "/api/courses/:id/exams/:eid/draft",
            post(exam_handlers::save_exam_draft).layer(write_layer.clone()),
        )
        .route(
            "/api/courses/:id/exams/:eid/my-result",
            get(exam_handlers::my_exam_result),
        )
        // ---- 班级名单：看板算“谁还没提交” ----
        .route(
            "/api/teacher/courses/:id/roster",
            get(teaching_handlers::get_roster).put(teaching_handlers::save_roster),
        )
        // ---- 课程教学班：一门课可挂多个班级 ----
        .route(
            "/api/teacher/courses/:id/classes",
            get(teaching_handlers::get_course_classes).post(teaching_handlers::attach_course_class),
        )
        .route(
            "/api/teacher/courses/:id/classes/:class_id",
            axum::routing::delete(teaching_handlers::detach_course_class),
        )
        .route(
            "/api/teacher/materials/:mid/answers",
            get(teaching_handlers::answer_stats),
        )
        // ---- 课堂看板：按课时汇总完成度 / 正确率 ----
        .route(
            "/api/teacher/courses/:id/board",
            get(teaching_handlers::lesson_board),
        )
        .route(
            "/api/teacher/courses/:id/growth",
            get(teaching_handlers::growth_curve),
        )
        // ---- 讨论区：教师开关与查看 / 学生查看与发言 ----
        .route(
            "/api/teacher/courses/:id/discussion",
            get(teaching_handlers::teacher_discussion).post(teaching_handlers::set_discussion),
        )
        .route(
            "/api/teacher/courses/:id/discussion/reply",
            post(teaching_handlers::teacher_reply),
        )
        .route(
            "/api/teacher/courses/:id/discussion/:mid",
            delete(teaching_handlers::delete_discussion),
        )
        .route(
            "/api/courses/:id/discussion",
            get(teaching_handlers::public_discussion),
        )
        .route(
            "/api/courses/:id/discussion",
            post(teaching_handlers::post_discussion).layer(write_layer.clone()),
        )
        .route(
            "/api/courses/:id/discussion/:mid/like",
            post(teaching_handlers::like_discussion).layer(write_layer.clone()),
        )
        .route("/api/teacher/files/:id", patch(handlers::toggle_file))
        .route("/api/teacher/files/:id", delete(handlers::delete_file))
        .route(
            "/api/teacher/files/:id/source",
            put(handlers::update_file_source)
                .layer(axum::extract::DefaultBodyLimit::max(24 * 1024 * 1024))
                .layer(write_layer.clone()),
        )
        .route(
            "/api/teacher/files/:id/raw",
            get(handlers::teacher_file_raw),
        )
        .route(
            "/api/teacher/files/:id/download",
            get(handlers::teacher_file_download),
        )
        .route("/api/files/:id/raw", get(handlers::file_raw))
        .route("/api/files/:id/download", get(handlers::file_download))
        // ---- OJ 显式身份/班级映射与受控名册同步（仅管理员） ----
        .route("/api/admin/oj-mappings", get(oj_mapping_handlers::state))
        .route(
            "/api/admin/oj-mappings/course-classes",
            get(oj_mapping_handlers::courses),
        )
        .route(
            "/api/admin/oj-mappings/oj-users",
            get(oj_mapping_handlers::oj_users),
        )
        .route(
            "/api/admin/oj-mappings/oj-classes",
            get(oj_mapping_handlers::oj_classes),
        )
        .route(
            "/api/admin/oj-mappings/students",
            post(oj_mapping_handlers::map_student),
        )
        .route(
            "/api/admin/oj-mappings/students/:id",
            delete(oj_mapping_handlers::unmap_student),
        )
        .route(
            "/api/admin/oj-mappings/classes",
            post(oj_mapping_handlers::map_class),
        )
        .route(
            "/api/admin/oj-mappings/classes/:id",
            delete(oj_mapping_handlers::unmap_class),
        )
        .route(
            "/api/admin/oj-mappings/classes/:id/preview",
            get(oj_mapping_handlers::preview),
        )
        .route(
            "/api/admin/oj-mappings/classes/:id/sync",
            post(oj_mapping_handlers::sync),
        )
        // ---- 全校学生名册：教师 Excel 送审 / 管理员审批与直导 ----
        .route(
            "/api/students/template.xlsx",
            get(student_handlers::template),
        )
        .route(
            "/api/teachers/template.xlsx",
            get(student_handlers::teacher_template),
        )
        .route(
            "/api/admin/teachers/import",
            post(student_handlers::admin_import_teachers)
                .layer(axum::extract::DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route(
            "/api/teacher/students/imports",
            post(student_handlers::teacher_submit)
                .layer(axum::extract::DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route(
            "/api/teacher/students/imports",
            get(student_handlers::teacher_list),
        )
        .route(
            "/api/admin/students/imports",
            get(student_handlers::admin_list_imports),
        )
        .route(
            "/api/admin/students/imports/:id/approve",
            post(student_handlers::admin_approve),
        )
        .route(
            "/api/admin/students/imports/:id/reject",
            post(student_handlers::admin_reject),
        )
        .route(
            "/api/admin/students/imports/:id",
            delete(student_handlers::admin_delete_batch),
        )
        // ---- 小管理员本校学生导入：服务端再次校验本校 school_admin + teacher ----
        .route(
            "/api/schools/:school_id/teachers/import",
            post(student_handlers::school_import_teachers)
                .layer(axum::extract::DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route(
            "/api/schools/:school_id/students/import",
            post(student_handlers::school_import_students)
                .layer(axum::extract::DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route(
            "/api/schools/:school_id/students",
            get(student_handlers::school_list_students),
        )
        .route(
            "/api/schools/:school_id/students/delete",
            post(student_handlers::school_delete_students),
        )
        .route(
            "/api/schools/:school_id/students/imports",
            get(student_handlers::school_list_imports),
        )
        // ---- 课程转让：本校小管理员审批 ----
        .route(
            "/api/schools/:school_id/transfers",
            get(transfer_handlers::school_list_transfers),
        )
        .route(
            "/api/schools/:school_id/transfers/:id/approve",
            post(transfer_handlers::school_approve_transfer),
        )
        .route(
            "/api/schools/:school_id/transfers/:id/reject",
            post(transfer_handlers::school_reject_transfer),
        )
        // ---- 课程转让：教师发起 / 管理员审批 ----
        .route("/api/teachers/directory", get(transfer_handlers::directory))
        .route(
            "/api/teacher/courses/:id/transfer",
            post(transfer_handlers::request_transfer),
        )
        .route(
            "/api/teacher/transfers",
            get(transfer_handlers::my_transfers),
        )
        .route(
            "/api/admin/transfers",
            get(transfer_handlers::admin_list_transfers),
        )
        .route(
            "/api/admin/transfers/:id/approve",
            post(transfer_handlers::admin_approve_transfer),
        )
        .route(
            "/api/admin/transfers/:id/reject",
            post(transfer_handlers::admin_reject_transfer),
        )
        // ---- 班级一年有效期：列表 / 管理员 Excel 重调 / 到期清扫 ----
        .route(
            "/api/admin/classes",
            get(student_handlers::admin_list_classes),
        )
        .route(
            "/api/teacher/classes",
            get(student_handlers::teacher_list_classes),
        )
        // 可挂到自己课程的候选班级（放开 owner 限制：本人名下 + 所属学校活跃班级）
        .route(
            "/api/teacher/classes/attachable",
            get(student_handlers::teacher_attachable_classes),
        )
        // ---- 成绩台账：教师可见班级 / 考试批次 / 单场分析 / 纵向趋势 / 线下导入 ----
        .route(
            "/api/teacher/grades/classes",
            get(grade_handlers::my_classes),
        )
        .route("/api/teacher/grades/exams", get(grade_handlers::exams))
        .route(
            "/api/teacher/grades/analysis",
            get(grade_handlers::analysis),
        )
        .route("/api/teacher/grades/trend", get(grade_handlers::trend))
        .route(
            "/api/teacher/grades/import",
            post(grade_handlers::import_offline)
                .layer(axum::extract::DefaultBodyLimit::max(12 * 1024 * 1024))
                .layer(write_layer.clone()),
        )
        // ---- 班主任指派：本校小管理员 / 平台管理员 ----
        .route(
            "/api/schools/:school_id/teachers",
            get(grade_handlers::school_teacher_options),
        )
        .route(
            "/api/schools/:school_id/classes/:class_id/head-teacher",
            put(grade_handlers::school_set_head_teacher).layer(write_layer.clone()),
        )
        .route(
            "/api/admin/classes/:class_id/head-teacher",
            put(grade_handlers::admin_set_head_teacher).layer(write_layer.clone()),
        )
        .route(
            "/api/schools/:school_id/classes",
            get(student_handlers::school_admin_list_classes),
        )
        .route(
            "/api/schools/:school_id/teacher/classes",
            get(student_handlers::teacher_school_list_classes),
        )
        .route(
            "/api/admin/classes/sweep",
            post(student_handlers::admin_sweep_classes),
        )
        .route(
            "/api/admin/classes/:id/members",
            post(student_handlers::admin_update_class_members)
                .layer(axum::extract::DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route(
            "/api/admin/students/import",
            post(student_handlers::admin_import)
                .layer(axum::extract::DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route(
            "/api/admin/students",
            get(student_handlers::admin_list_students),
        )
        .route(
            "/api/admin/students/delete",
            post(student_handlers::admin_delete_students),
        )
        // ---- 学生名册导出：管理员全校 / 小管理员本校（按学校、入学年份、班级筛选） ----
        .route(
            "/api/admin/students/export.csv",
            get(student_handlers::admin_export_students),
        )
        .route(
            "/api/schools/:school_id/students/export.csv",
            get(student_handlers::school_export_students),
        )
        // ---- 留级特批：教师申请 / 教师与学校查看 / 平台管理员审批 ----
        .route(
            "/api/teacher/retentions",
            get(student_handlers::teacher_list_retentions)
                .post(student_handlers::teacher_apply_retention)
                .layer(staff_write_layer.clone()),
        )
        .route(
            "/api/schools/:school_id/retentions",
            get(student_handlers::school_list_retentions),
        )
        .route(
            "/api/admin/retentions",
            get(student_handlers::admin_list_retentions),
        )
        .route(
            "/api/admin/retentions/:id/approve",
            post(student_handlers::admin_approve_retention).layer(staff_write_layer.clone()),
        )
        .route(
            "/api/admin/retentions/:id/reject",
            post(student_handlers::admin_reject_retention).layer(staff_write_layer.clone()),
        )
        .with_state(state.clone());

    // 静态页：/ 与 /login 统一登录入口，/student 学生端，/teacher 教师端，/admin 管理员端
    let css = static_dir.join("site.css");
    let js = static_dir.join("site.js");
    let pages = Router::new();
    let pages = pages
            .route("/", get(handlers::page_login))
            .route("/student", get(handlers::page_student))
            // 登录后的课程、教学与管理工作台。
            .route("/platform", get(handlers::page_platform))
            .route("/platform/", get(handlers::page_platform))
            .route("/platform.html", get(handlers::page_platform))
            .route("/teacher", get(handlers::page_teacher))
            .route("/programming", get(handlers::page_programming))
            .route("/admin", get(handlers::page_admin))
            .route("/schools", get(handlers::page_schools))
            .route("/login", get(handlers::page_login))
            // 静态资源缓存策略：带 ?v=xxx 才长缓存，不带版本号一律 no-cache。
            // 反过来（无脑 immutable）会出事：改完 site.js 学生浏览器一年都不来取新版。
            .route(
                "/site.css",
                get(
                    move |q: axum::extract::Query<std::collections::HashMap<String, String>>,
                          h: axum::http::HeaderMap| {
                        let css = css.clone();
                        async move { serve_asset(css, "text/css; charset=utf-8", q, h).await }
                    },
                ),
            )
            .route(
                "/site.js",
                get(
                    move |q: axum::extract::Query<std::collections::HashMap<String, String>>,
                          h: axum::http::HeaderMap| {
                        let js = js.clone();
                        async move {
                            serve_asset(js, "application/javascript; charset=utf-8", q, h).await
                        }
                    },
                ),
            )
            .nest_service("/static", ServeDir::new(static_dir.clone()))
            .with_state(state.clone())
            // `/static` 下还有 OCR/图片等资源，但 HTML 页面不能再被绕过登录直接下载。
            // 含 .htm/.html（含常见百分号编码）的静态请求一律 404，页面只能走带鉴权的入口。
            // 静态资源一律 no-cache（ServeDir 带 Last-Modified，条件请求回源校验）：
            // 此前缺失文件会落回 site.css 兜底且无缓存头，错误 200 被浏览器启发式缓存，
            // 文件恢复后图片仍加载失败。现在缺失直接 404，恢复后刷新即生效。
            .layer(axum::middleware::from_fn(
                |req: axum::http::Request<axum::body::Body>, next: axum::middleware::Next| async move {
                    let path = req.uri().path().to_ascii_lowercase();
                    let is_static = path.starts_with("/static/");
                    if is_static && (path.contains(".htm") || path.contains("%2ehtm")) {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    let mut resp = next.run(req).await;
                    if is_static {
                        resp.headers_mut().insert(
                            axum::http::header::CACHE_CONTROL,
                            axum::http::HeaderValue::from_static("no-cache"),
                        );
                    }
                    resp
                },
            ));

    // 同源收紧：前端页面全部由本服务自己伺服，业务请求都是相对路径（同源），
    // 不需要放开任意 Origin。只放行与请求 Host 完全一致的 Origin，
    // 挡掉第三方站点跨域读取公开接口；无 Origin 的非浏览器调用（Agent Bridge 等）不受影响。
    let cors = CorsLayer::new()
        .allow_origin(tower_http::cors::AllowOrigin::predicate(|origin, parts| {
            let Ok(origin) = origin.to_str() else {
                return false;
            };
            let host = parts
                .headers
                .get(axum::http::header::HOST)
                .and_then(|h| h.to_str().ok())
                .unwrap_or("");
            let origin_host = origin.split("://").nth(1).unwrap_or("");
            !host.is_empty() && origin_host == host
        }))
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .merge(api)
        .merge(pages)
        // CORS 用 overriding 覆盖了 Vary 头，所以它必须先执行、压缩必须在外层：
        // 反过来的话压缩加的 `Vary: Accept-Encoding` 会被 CORS 冲掉，
        // 中间缓存就可能把 gzip 的 body 发给没声明支持压缩的客户端。
        .layer(cors)
        // 教师/管理员写接口按 IP 限流；GET 浏览、轮询、下载不受影响
        .layer(staff_write_layer)
        // 压缩：学生端每 4 秒一次轮询，body 从几十 KB 压到几 KB，局域网也省带宽
        .layer(CompressionLayer::new())
        // tower-http 的压缩层不会自己写 `Vary: Accept-Encoding`，而响应确实随这个头变化。
        // 少了它，中间缓存（学校出口的代理 / CDN）可能把 gzip 的字节原样发给不支持压缩的客户端。
        .layer(axum::middleware::from_fn(ensure_vary_encoding))
        // 超时：按路径区分。上传要读完整请求体，300MB 的课件在百兆局域网也要几十秒，
        // 用统一的 30s 会把它拦腰掐断（实测慢速上传返回 408）。
        // 其余接口保持短超时，慢查询/慢客户端不会一直占着连接。
        .layer(axum::middleware::from_fn({
            let normal = Duration::from_secs(request_timeout_secs.max(5));
            move |req: axum::http::Request<axum::body::Body>, next: axum::middleware::Next| {
                async move {
                    let limit = if is_long_running(req.uri().path(), req.method()) {
                        Duration::from_secs(UPLOAD_TIMEOUT_SECS)
                    } else {
                        normal
                    };
                    match tokio::time::timeout(limit, next.run(req)).await {
                        Ok(resp) => resp,
                        Err(_) => (
                            StatusCode::REQUEST_TIMEOUT,
                            axum::Json(serde_json::json!({
                                "error": "请求超时，请重试",
                                "code": "timeout"
                            })),
                        )
                            .into_response(),
                    }
                }
            }
        }))
        // 并发上限：真打满时排队而不是把内存打爆
        .layer(ConcurrencyLimitLayer::new(max_concurrency.max(64)))
        .layer(TraceLayer::new_for_http())
        // 最外层：第三方站点的跨站写请求直接 403（CSRF 纵深防御）
        .layer(axum::middleware::from_fn(origin_guard::guard))
}

/// 上传专用超时：够 300MB 在千兆局域网传完并落盘（含 gzip 压缩耗时）。
const UPLOAD_TIMEOUT_SECS: u64 = 600;

/// 教师/管理员写接口才走 staff 限流；GET/HEAD/OPTIONS 浏览与轮询不占额度。
fn is_staff_write(path: &str, method: &Method) -> bool {
    let staff = path.starts_with("/api/teacher") || path.starts_with("/api/admin");
    let write = !(method == Method::GET || method == Method::HEAD || method == Method::OPTIONS);
    staff && write
}

/// 给所有响应补上 `Vary: Accept-Encoding`（已有的 Vary 值保留，只追加）。
async fn ensure_vary_encoding(
    req: axum::http::Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> Response {
    let mut resp = next.run(req).await;
    let already = resp
        .headers()
        .get(header::VARY)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_ascii_lowercase().contains("accept-encoding"))
        .unwrap_or(false);
    if already {
        return resp;
    }
    let merged = match resp
        .headers()
        .get(header::VARY)
        .and_then(|v| v.to_str().ok())
    {
        Some(v) => format!("{v}, accept-encoding"),
        None => "accept-encoding".to_string(),
    };
    if let Ok(val) = HeaderValue::from_str(&merged) {
        resp.headers_mut().insert(header::VARY, val);
    }
    resp
}

/// 需要放宽超时的路径：只有“要读完整请求体”和“要写大响应体”的接口。
fn is_long_running(path: &str, method: &axum::http::Method) -> bool {
    if method == axum::http::Method::POST && path.ends_with("/files") {
        return true; // 教师上传课件
    }
    // AI 分析要等模型生成，可能几十秒，给足超时（适配器自身 60s 封顶）
    if path.ends_with("/ai-analysis")
        || path.ends_with("/ai-config/test")
        || path.ends_with("/teacher/ai/assist")
        || path.ends_with("/teacher/ai/config/test")
        || path.ends_with("/ai-config/test")
        || path.ends_with("/exams/generate-questions")
    {
        return true;
    }
    // 下面是下载入口。注意响应体是流式下发的，超时只算到“返回响应头”，
    // 慢速下载不会被这里的值掐断，列出来是为了以后改成聚合响应时不踩坑。
    path.contains("/download") || path.ends_with("/raw")
}

/// 静态资源（site.css / site.js）下发。
///
/// 缓存策略跟 URL 里的版本号绑定：
/// - 带 `?v=xxx`：文件名+版本号就是内容指纹，可以 immutable 长缓存一年；
/// - 不带 `?v=`：只能 no-cache + ETag，每次回来问一句，变了立刻拿到新的。
///
/// 之所以不敢无脑长缓存，是因为 HTML 里 <script src="/site.js"> 曾经不带版本号，
/// 结果改完 JS 学生浏览器永远用旧的，还以为是后端没生效。
async fn serve_asset(
    path: std::path::PathBuf,
    mime: &'static str,
    q: axum::extract::Query<std::collections::HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let versioned = q.get("v").map(|v| !v.is_empty()).unwrap_or(false);
    let (bytes, mtime) = match tokio::fs::read(&path).await {
        Ok(b) => {
            let m = tokio::fs::metadata(&path)
                .await
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            (b, m)
        }
        Err(_) => return (StatusCode::NOT_FOUND, "not found").into_response(),
    };
    let etag = format!("W/\"{}-{mtime}\"", bytes.len());
    // 不带版本号时靠 ETag 省流量：内容没变就回 304 空体
    if !versioned
        && headers
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .map(|v| v == etag)
            .unwrap_or(false)
    {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (
                    header::ETAG,
                    HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("")),
                ),
                (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            ],
        )
            .into_response();
    }
    let cache_control = if versioned {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(
            header::ETAG,
            HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("")),
        )
        .header(
            header::CACHE_CONTROL,
            HeaderValue::from_static(cache_control),
        )
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[cfg(test)]
mod staff_limit_tests {
    use super::*;

    #[test]
    fn limits_staff_writes_only() {
        assert!(is_staff_write("/api/teacher/courses", &Method::POST));
        assert!(is_staff_write(
            "/api/admin/teachers/1/approve",
            &Method::PUT
        ));
        assert!(!is_staff_write("/api/teacher/courses", &Method::GET));
        assert!(!is_staff_write(
            "/api/courses/1/materials/2/answers",
            &Method::POST
        ));
        assert!(!is_staff_write("/api/health", &Method::POST));
    }
}
