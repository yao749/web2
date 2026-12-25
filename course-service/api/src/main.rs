#![forbid(unsafe_code)]
mod account_closure_handlers;
mod ai_handlers;
mod cache;
mod certificate_handlers;
mod config;
mod dto;
mod error;
mod exam_handlers;
mod gomoku_handlers;
mod grade_handlers;
mod handlers;
mod intern_request_handlers;
mod login_ip_whitelist_handlers;
mod middleware;
mod network_handlers;
mod oj_mapping_handlers;
mod origin_guard;
mod pptx_handlers;
mod programming_handlers;
mod ratelimit;
mod redis_versions;
mod routes;
mod schedule_handlers;
mod school_handlers;
mod session_handlers;
mod state;
mod student_handlers;
mod suggestion_handlers;
mod teacher_ai_handlers;
mod teaching_handlers;
mod theme_handlers;
mod transfer_handlers;
mod wrong_question_handlers;

use std::sync::Arc;

use application::{
    AiService, AuthService, CertificateService, CourseService, DeckImportService, DeckService,
    DiscussionService, ExamService, NetworkControlService, ScheduleService, SchoolAiService,
    StudentImportService, SuggestionService, TeacherAiService, TeacherImportService,
    TeachingService, ThemeService, UploadService, WrongQuestionService,
};
use infrastructure::db::{
    ai_config_repo::MySqlAiConfigRepository,
    certificate_repo::MySqlCertificateRepository,
    course_repo::MySqlCourseRepository,
    deck_answer_repo::MySqlDeckAnswerRepository,
    discussion_repo::MySqlDiscussionRepository,
    exam_repo::MySqlExamRepository,
    exam_submission_repo::MySqlExamSubmissionRepository,
    file_repo::MySqlCourseFileRepository,
    gomoku_repo::MySqlGomokuRepository,
    grade_repo::MySqlGradeRepository,
    intern_request_repo::MySqlInternRequestRepository,
    lesson_repo::{MySqlLessonRepository, MySqlMaterialRepository, MySqlSessionRepository},
    roster_repo::MySqlRosterRepository,
    schedule_repo::MySqlScheduleRepository,
    session_repo::MySqlUserSessionRepository,
    student_repo::{MySqlStudentImportRepository, MySqlStudentRepository},
    suggestion_repo::MySqlSuggestionRepository,
    teacher_ai_repo::MySqlTeacherAiConfigRepository,
    teacher_repo::MySqlTeacherRepository,
    theme_repo::MySqlThemeRepository,
    wrong_question_repo::MySqlWrongQuestionRepository,
};
use infrastructure::{
    connect_with, CalamineSheetParser, DevMailer, DocxPaperParser, HttpLocalAgent, JwtIssuer,
    LocalFileStore, OpenAiAnalyzer, PythonPptxParser, Sha256Fingerprint, Sm3Hasher, SmtpMailer,
};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let cfg = config::Config::from_env();
    // 日志会长期留存（journald / docker logs / 屏幕截图），不能把口令打出去
    tracing::info!("连接数据库 {}", mask_secret(&cfg.database_url));

    // Redis 只共享课程版本；配置错误或连接失败时明确降级为本地 TTL，不阻断启动。
    let cache_redis = match cfg.cache_redis_url.as_deref() {
        Some(url) => match redis_versions::RedisVersions::connect(url).await {
            Ok(redis) => {
                tracing::info!("课程版本号已启用 Redis 共享协调");
                Some(redis)
            }
            Err(error) => {
                tracing::warn!("Redis 不可用，课程版本退回进程内 TTL：{error}");
                None
            }
        },
        None => None,
    };
    let caches = Arc::new(cache::Caches::with_redis(cache_redis));
    let pool = connect_with(
        &cfg.database_url,
        infrastructure::db::pool::PoolConfig {
            max_connections: cfg.db_max_connections,
            statement_timeout: std::time::Duration::from_secs(cfg.db_statement_timeout_secs),
            ..Default::default()
        },
    )
    .await?;
    let schema_manifest = infrastructure::Manifest::load().map_err(anyhow::Error::msg)?;
    infrastructure::db::schema_guard::verify(&pool, &schema_manifest).await.map_err(|message| {
        anyhow::anyhow!("启动失败：数据库 schema 校验未通过：{message}。请使用迁移工具预检并在隔离库验证后上线；服务不会自动执行 DDL。")
    })?;
    tracing::info!(
        "数据库 schema 校验通过：version {}",
        schema_manifest.schema_version
    );
    tracing::info!(
        "MySQL 连接池上限 {} 条，单条 SQL 上限 {}s；请求超时 {}s，并发上限 {}；LIVE 会话存活窗口 {}h",
        cfg.db_max_connections,
        cfg.db_statement_timeout_secs,
        cfg.request_timeout_secs,
        cfg.max_concurrency,
        infrastructure::db::lesson_repo::live_max_age_hours()
    );

    tokio::fs::create_dir_all(&cfg.upload_root).await?;

    let teachers = Arc::new(MySqlTeacherRepository::new(pool.clone()));
    let sessions = Arc::new(MySqlUserSessionRepository::new(pool.clone()));
    let courses_repo = Arc::new(MySqlCourseRepository::new(pool.clone()));
    let files_repo = Arc::new(MySqlCourseFileRepository::new(pool.clone()));
    let teachers_for_transfer = teachers.clone();
    let courses_for_transfer = courses_repo.clone();

    let hasher = Arc::new(Sm3Hasher::default());
    let tokens = Arc::new(JwtIssuer::new(&cfg.jwt_secret, cfg.jwt_ttl_hours));
    tokio::fs::create_dir_all(&cfg.upload_temp_dir).await?;
    let store = Arc::new(
        LocalFileStore::new(cfg.upload_root.clone()).with_temp_dir(cfg.upload_temp_dir.clone()),
    );

    let mailer: Arc<dyn domain::ports::Mailer> = match &cfg.smtp_host {
        Some(host) => Arc::new(SmtpMailer {
            host: host.clone(),
            port: cfg.smtp_port,
            user: cfg.smtp_user.clone(),
            pass: cfg.smtp_pass.clone(),
            from: cfg.smtp_from.clone(),
            secure: cfg.smtp_secure,
            starttls: cfg.smtp_starttls,
        }),
        None => Arc::new(DevMailer),
    };
    let fingerprints = Arc::new(Sha256Fingerprint);
    let membership_repo_for_import = Arc::new(
        infrastructure::db::school_membership_repo::MySqlSchoolMembershipRepository::new(
            pool.clone(),
        ),
    );
    let school_access = Arc::new(application::SchoolAccess::new(
        membership_repo_for_import.clone(),
    ));
    let login_ip_allowlist = crate::ratelimit::SharedIpAllowlist::new();
    let login_ip_refresher: Arc<dyn application::login_ip_whitelist::IpAllowlistRefresher> =
        Arc::new(login_ip_allowlist.clone());
    let login_ip_whitelists = Arc::new(application::LoginIpWhitelistService::new(
        Arc::new(
            infrastructure::db::login_ip_whitelist_repo::MySqlLoginIpWhitelistRepository::new(
                pool.clone(),
            ),
        ),
        school_access.clone(),
        login_ip_refresher,
    ));
    match login_ip_whitelists.refresh_allowlist().await {
        Ok(count) => tracing::info!("登录 IP 白名单已加载：{count} 条已批准规则"),
        Err(error) => tracing::warn!("启动加载登录 IP 白名单失败（仍保留环境变量种子）：{error}"),
    }
    let auth = Arc::new(AuthService::new(
        teachers.clone(),
        sessions,
        hasher.clone(),
        tokens,
        mailer,
        fingerprints,
        cfg.jwt_ttl_hours,
        school_access.clone(),
    ));
    let sheet_parser = Arc::new(CalamineSheetParser);
    let teacher_imports = Arc::new(TeacherImportService::new(
        teachers.clone(),
        hasher,
        sheet_parser.clone(),
        membership_repo_for_import.clone(),
    ));
    let lessons_repo = Arc::new(MySqlLessonRepository::new(pool.clone()));
    let materials_repo = Arc::new(MySqlMaterialRepository::new(pool.clone()));
    let sessions_repo = Arc::new(MySqlSessionRepository::new(pool.clone()));

    let courses = Arc::new(CourseService::new(
        courses_repo.clone(),
        files_repo.clone(),
        Arc::new(
            infrastructure::db::platform_capability_repo::MySqlPlatformCapabilityRepository::new(
                pool.clone(),
            ),
        ),
    ));
    let store_for_schedule = store.clone();
    let store_for_certificates = store.clone();
    let store_for_theme = store.clone();
    let schedule_parser = sheet_parser.clone();
    let store_for_uploads = store.clone();
    let uploads = Arc::new(UploadService::new(
        courses_repo.clone(),
        files_repo.clone(),
        materials_repo.clone(),
        store_for_uploads,
    ));
    let account_closures = Arc::new(application::AccountClosureService::new(
        teachers.clone(),
        Arc::new(
            infrastructure::db::account_closure_repo::MySqlAccountClosureRepository::new(
                pool.clone(),
            ),
        ),
        store,
    ));
    let intern_requests = Arc::new(application::InternRequestService::new(
        teachers.clone(),
        Arc::new(MySqlInternRequestRepository::new(pool.clone())),
    ));
    let answers_repo = Arc::new(MySqlDeckAnswerRepository::new(pool.clone()));
    let teaching = Arc::new(TeachingService::new(
        courses_repo.clone(),
        lessons_repo.clone(),
        materials_repo.clone(),
        sessions_repo,
        files_repo,
        answers_repo.clone(),
        application::teaching::TeachingClassAccess {
            classes: Arc::new(infrastructure::MySqlClassRepository::new(pool.clone())),
            rosters: Arc::new(MySqlRosterRepository::new(pool.clone())),
        },
    ));
    let roster_repo = Arc::new(MySqlRosterRepository::new(pool.clone()));
    let wrong_question_repo: Arc<dyn domain::repository::WrongQuestionRepository> =
        Arc::new(MySqlWrongQuestionRepository::new(pool.clone()));
    let wrong_questions = Arc::new(WrongQuestionService::new(wrong_question_repo.clone()));
    let deck = Arc::new(DeckService::new(
        courses_repo.clone(),
        materials_repo,
        answers_repo,
        roster_repo.clone(),
        lessons_repo,
        wrong_question_repo.clone(),
    ));
    let discussion_repo = Arc::new(MySqlDiscussionRepository::new(pool.clone()));
    // PPTX 导入：解析器走 python-pptx 子进程，图片随导入落成课程文件
    let deck_import = Arc::new(DeckImportService::new(
        courses_repo.clone(),
        uploads.clone(),
        Arc::new(PythonPptxParser::from_env()),
    ));
    let courses_repo_for_ai = courses_repo.clone();
    let courses_repo_for_exams = courses_repo.clone();
    let courses_repo_for_grades = courses_repo.clone();
    // 成绩台账：在线考试交卷自动写 + 线下导入；排名/进退步只读这一张表
    let grades = Arc::new(application::GradeService::new(
        Arc::new(MySqlGradeRepository::new(pool.clone())),
        courses_repo_for_grades,
        Arc::new(infrastructure::MySqlClassRepository::new(pool.clone())),
        sheet_parser.clone(),
        membership_repo_for_import.clone(),
    ));
    let discussion = Arc::new(DiscussionService::new(
        courses_repo,
        discussion_repo,
        roster_repo.clone(),
    ));

    // AI 解题分析 + 教师课件 AI 助手共用同一个 OpenAI 兼容适配器
    let ai_config_repo = Arc::new(MySqlAiConfigRepository::new(pool.clone()));
    let analyzer = Arc::new(OpenAiAnalyzer::new());
    let teacher_ai = Arc::new(TeacherAiService::new(
        Arc::new(MySqlTeacherAiConfigRepository::new(pool.clone())),
        analyzer.clone(),
        Arc::new(HttpLocalAgent::new()),
        courses_repo_for_ai,
    ));
    let school_ai = Arc::new(SchoolAiService::new(
        Arc::new(infrastructure::MySqlSchoolAiConfigRepository::new(
            pool.clone(),
        )),
        Arc::new(
            infrastructure::db::school_membership_repo::MySqlSchoolMembershipRepository::new(
                pool.clone(),
            ),
        ),
        analyzer.clone(),
        deck.clone(),
    ));
    let ai = Arc::new(AiService::with_school_ai(
        ai_config_repo.clone(),
        analyzer.clone(),
        deck.clone(),
        Some(school_ai.clone()),
    ));

    // 考试：教师设置 / 试卷识别出题 / 学生倒计时作答；图片识别复用同一份 AI 配置
    let exams = Arc::new(ExamService::new(
        courses_repo_for_exams,
        Arc::new(MySqlExamRepository::new(pool.clone())),
        Arc::new(MySqlExamSubmissionRepository::new(pool.clone())),
        roster_repo.clone(),
        uploads.clone(),
        Arc::new(DocxPaperParser),
        analyzer,
        ai_config_repo,
        wrong_question_repo,
        grades.clone(),
    ));

    let students = Arc::new(StudentImportService::new(
        Arc::new(MySqlStudentRepository::new(pool.clone())),
        Arc::new(MySqlStudentImportRepository::new(pool.clone())),
        sheet_parser,
        Arc::new(infrastructure::MySqlClassRepository::new(pool.clone())),
        membership_repo_for_import,
    ));

    let platform_capability_repo = Arc::new(
        infrastructure::db::platform_capability_repo::MySqlPlatformCapabilityRepository::new(
            pool.clone(),
        ),
    );
    let transfers = Arc::new(application::TransferService::new(
        courses_for_transfer,
        teachers_for_transfer,
        Arc::new(infrastructure::MySqlTransferRepository::new(pool.clone())),
        platform_capability_repo,
        school_access.clone(),
    ));

    let schedules = Arc::new(ScheduleService::new(
        Arc::new(MySqlScheduleRepository::new(pool.clone())),
        store_for_schedule,
        schedule_parser,
    ));

    let certificates = Arc::new(CertificateService::new(
        Arc::new(MySqlCertificateRepository::new(pool.clone())),
        store_for_certificates,
    ));

    let themes = Arc::new(ThemeService::new(
        Arc::new(MySqlThemeRepository::new(pool.clone())),
        store_for_theme,
    ));

    let suggestions = Arc::new(SuggestionService::new(
        Arc::new(MySqlSuggestionRepository::new(pool.clone())),
        school_access.clone(),
    ));

    let network = Arc::new(NetworkControlService::new(
        Arc::new(infrastructure::MySqlNetworkControlRepository::new(
            pool.clone(),
        )),
        Arc::new(infrastructure::Sha256Fingerprint),
    ));

    // 第五章五子棋：按课程名册配对与共享棋局（规则在 domain::gomoku，事务在仓储）
    let gomoku = Arc::new(application::GomokuService::new(Arc::new(
        MySqlGomokuRepository::new(pool.clone()),
    )));

    let ready_pool = pool.clone();
    let db_ready: Arc<dyn Fn() -> infrastructure::db::pool::PoolReadyFuture + Send + Sync> =
        Arc::new(move || {
            let pool = ready_pool.clone();
            Box::pin(async move { infrastructure::db::pool::ping(&pool).await })
        });
    let state = state::AppState {
        db_ready,
        auth,
        account_closures,
        intern_requests,
        courses,
        uploads,
        teaching,
        deck,
        gomoku,
        deck_import,
        discussion,
        ai,
        school_ai,
        teacher_ai,
        network,
        exams,
        wrong_questions,
        grades,
        students,
        teacher_imports,
        transfers,
        schedules,
        certificates,
        themes,
        suggestions,
        oj_mappings: Arc::new(application::OjMappingService::new(Arc::new(
            infrastructure::MySqlOjMappingRepository::new(pool.clone()),
        ))),
        platform_capabilities: {
            let repository = Arc::new(
                infrastructure::db::platform_capability_repo::MySqlPlatformCapabilityRepository::new(
                    pool.clone(),
                ),
            );
            Arc::new(application::platform_capability::PlatformCapabilityService::new(
                repository,
                Arc::new(infrastructure::db::school_membership_repo::MySqlSchoolMembershipRepository::new(pool.clone())),
            ))
        },
        programming: Arc::new(application::programming::ProgrammingService::new(
            Arc::new(infrastructure::db::programming_repo::MySqlProgrammingProblemRepository::new(pool.clone())),
            Arc::new(infrastructure::db::platform_capability_repo::MySqlPlatformCapabilityRepository::new(pool.clone())),
        )),
        school_memberships: Arc::new(
            application::school_membership::SchoolMembershipService::new(Arc::new(
                infrastructure::db::school_membership_repo::MySqlSchoolMembershipRepository::new(
                    pool.clone(),
                ),
            )),
        ),
        school_access,
        login_ip_whitelists,
        login_ip_allowlist,
        static_dir: Arc::new(cfg.static_dir.clone()),
        max_upload_bytes: 300 * 1024 * 1024,
        upload_gate: Arc::new(tokio::sync::Semaphore::new(2)),
        caches,
        require_student_login: cfg.require_student_login,
        tls_port: cfg
            .tls_bind
            .rsplit(':')
            .next()
            .and_then(|p| p.parse().ok())
            .unwrap_or(9001),
    };

    let app = routes::build(state.clone(), cfg.request_timeout_secs, cfg.max_concurrency);

    // 僵尸会话巡检：启动先扫一次（清掉上次异常退出留下的残影），之后每 10 分钟一次。
    // 扫到就递增对应课程的版本号，学生端下次轮询（≤4s）才会收到“已下课”。
    {
        let state = state.clone();
        tokio::spawn(async move {
            sweep_stale_sessions(&state).await;
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(600));
            tick.tick().await; // 首个 tick 立即返回，上面已扫过，跳过
            loop {
                tick.tick().await;
                sweep_stale_sessions(&state).await;
            }
        });
    }

    // 考试草稿到点巡检：每 30 秒扫一次，把“已到截止时间、有草稿、未交卷”的答卷自动判分。
    // 前端倒计时到点也会交卷，两边都做是为了防止学生直接关页/断网。
    {
        let state = state.clone();
        tokio::spawn(async move {
            sweep_expired_exam_drafts(&state).await;
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
            tick.tick().await; // 首个 tick 立即返回，上面已扫过
            loop {
                tick.tick().await;
                sweep_expired_exam_drafts(&state).await;
            }
        });
    }

    // 班级一年有效期巡检：启动扫一次，之后每小时扫一次；到期班级置 expired 并解绑学生。
    {
        let state = state.clone();
        tokio::spawn(async move {
            match state.students.sweep_classes().await {
                Ok((e, u)) if e > 0 => {
                    tracing::info!("班级到期清扫：{e} 个班级过期，解绑 {u} 名学生")
                }
                Ok(_) => {}
                Err(err) => tracing::warn!("班级到期清扫失败：{err}"),
            }
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
            tick.tick().await;
            loop {
                tick.tick().await;
                match state.students.sweep_classes().await {
                    Ok((e, u)) if e > 0 => {
                        tracing::info!("班级到期清扫：{e} 个班级过期，解绑 {u} 名学生")
                    }
                    Ok(_) => {}
                    Err(err) => tracing::warn!("班级到期清扫失败：{err}"),
                }
            }
        });
    }

    // 退出信号统一走一个广播：HTTP 与 HTTPS 两个监听都要优雅关闭，
    // 不然重启那一刻正在提交作答/上传文件的学生会直接断连。
    let (stop_tx, _) = tokio::sync::broadcast::channel::<()>(1);
    {
        let stop_tx = stop_tx.clone();
        tokio::spawn(async move {
            shutdown_signal().await;
            let _ = stop_tx.send(());
        });
    }

    // HTTPS：自签证书放在 data/certs 下，首次启动自动生成，之后复用。
    // HTTP 默认只监听回环，避免账号口令和大文件以明文穿过局域网；
    // 内网设备统一走 HTTPS 9001（或由 nginx 终止 TLS 后转发到 127.0.0.1:9000）。
    if cfg.tls_enabled {
        if !is_loopback_bind(&cfg.bind) {
            tracing::warn!(
                "明文 HTTP 正在监听 {}，局域网可直接绕过 HTTPS；如非反向代理场景，请把 BIND 改为 127.0.0.1:9000",
                cfg.bind
            );
        }
        // rustls 0.23 要求显式选择加密后端
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (cert_path, key_path) = ensure_self_signed(&cfg.cert_dir)?;
        let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(&cert_path, &key_path)
            .await
            .map_err(|e| anyhow::anyhow!("加载 TLS 证书失败：{e}"))?;
        let tls_addr: std::net::SocketAddr = cfg.tls_bind.parse()?;
        tracing::info!("course-service HTTPS 已监听 https://{}", cfg.tls_bind);
        let tls_app = app.clone();
        let http_addr = cfg.bind.clone();
        let http_app = app;
        let tls_handle = axum_server::Handle::new();
        {
            let handle = tls_handle.clone();
            let mut rx = stop_tx.subscribe();
            tokio::spawn(async move {
                let _ = rx.recv().await;
                // 给在途请求最多 10 秒收尾（大文件上传不至于被腰斩）
                handle.graceful_shutdown(Some(std::time::Duration::from_secs(10)));
            });
        }
        tokio::spawn(async move {
            if let Err(e) = axum_server::bind_rustls(tls_addr, tls)
                .handle(tls_handle)
                .serve(tls_app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await
            {
                tracing::error!("HTTPS 服务退出：{e}");
            }
        });
        let listener = tokio::net::TcpListener::bind(&http_addr).await?;
        tracing::info!("course-service 已启动：http://{}", http_addr);
        let mut rx = stop_tx.subscribe();
        axum::serve(
            listener,
            http_app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = rx.recv().await;
        })
        .await?;
    } else {
        let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
        tracing::info!("course-service 已启动：http://{}（HTTPS 未开启）", cfg.bind);
        let mut rx = stop_tx.subscribe();
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = rx.recv().await;
        })
        .await?;
    }
    tracing::info!("学生端 /   教师端 /teacher   接口 /api");
    Ok(())
}

/// 巡检僵尸会话：教师关浏览器/断电后不会有“下课”请求，记录会一直停在 LIVE。
/// 收尾之后必须递增这些课的版本号 —— 学生端是拿版本号做增量轮询的，
/// 不 bump 的话它会一直收到 `unchanged`，界面停在“正在上课”。
/// 到点考试自动判分：分批扫，单轮最多 5 批，避免一次积压把启动拖住。
async fn sweep_expired_exam_drafts(state: &state::AppState) {
    for _ in 0..5 {
        match state.exams.sweep_expired_drafts(200).await {
            Ok(0) => break,
            Ok(n) => tracing::info!("考试到点自动判分：{n} 份"),
            Err(e) => {
                tracing::warn!("考试草稿巡检失败：{e}");
                break;
            }
        }
    }
}

async fn sweep_stale_sessions(state: &state::AppState) {
    match state.teaching.expire_stale_sessions().await {
        Ok(ids) if !ids.is_empty() => {
            for id in &ids {
                state.caches.invalidate_live(id).await;
            }
            tracing::warn!("已收尾 {} 门课的超时未结束会话：{:?}", ids.len(), ids);
        }
        Ok(_) => {}
        Err(e) => tracing::error!("僵尸会话巡检失败：{e}"),
    }
}

/// 把 `scheme://user:password@host/db` 里的口令替换掉，其他部分保留（排障要靠这些）。
fn mask_secret(url: &str) -> String {
    // 只看 authority 段：最后一个 '@' 之前那部分
    let (head, tail) = match url.rsplit_once('@') {
        Some(v) => v,
        None => return url.to_string(),
    };
    // 口令分隔符必须是 "://" 之后的冒号，否则匹配到的是 scheme 自己的冒号
    let after_scheme = match head.find("://") {
        Some(i) => i + 3,
        None => return url.to_string(),
    };
    let colon = match head[after_scheme..].find(':') {
        Some(i) => after_scheme + i,
        None => return url.to_string(), // 没有口令段，原样返回
    };
    format!("{}:***@{tail}", &head[..colon])
}

/// 等 Ctrl+C 或 SIGTERM（Linux 上用 systemd/docker 停服发的是 SIGTERM）
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("收到退出信号，等待在途请求收尾……");
}

/// 判断明文 HTTP 是否只绑定在回环地址上。
fn is_loopback_bind(bind: &str) -> bool {
    bind.parse::<std::net::SocketAddr>()
        .map(|addr| addr.ip().is_loopback())
        .unwrap_or(false)
}

/// 生成/读取自签证书（rcgen 生成，浏览器会提示“不受信任”，
/// 内网使用建议把 cert 分发到客户端，或换成学校统一签发的证书）。
fn ensure_self_signed(
    dir: &std::path::Path,
) -> anyhow::Result<(std::path::PathBuf, std::path::PathBuf)> {
    let cert = dir.join("server.crt");
    let key = dir.join("server.key");
    if cert.exists() && key.exists() {
        return Ok((cert, key));
    }
    std::fs::create_dir_all(dir)?;
    // SAN 里除了 localhost/127.0.0.1，再带上机器名和局域网 IP，
    // 这样学生用 https://教师机IP:9001 访问时证书名字才对得上
    let mut names = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    if let Ok(host) = std::env::var("COMPUTERNAME") {
        if !host.is_empty() {
            names.push(host);
        }
    }
    if let Some(ip) = local_ipv4() {
        names.push(ip);
    }
    let generated = rcgen::generate_simple_self_signed(names)?;
    std::fs::write(&cert, generated.cert.pem())?;
    std::fs::write(&key, generated.key_pair.serialize_pem())?;
    tracing::info!("已生成自签证书：{}", cert.display());
    Ok((cert, key))
}

/// 不发包、只借路由表拿本机出口 IPv4（用于写进证书 SAN）
fn local_ipv4() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let addr = sock.local_addr().ok()?;
    match addr.ip() {
        std::net::IpAddr::V4(v4) if !v4.is_loopback() => Some(v4.to_string()),
        _ => None,
    }
}
