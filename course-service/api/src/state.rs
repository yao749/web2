use std::sync::Arc;

use application::{
    AccountClosureService, AiService, AuthService, CertificateService, CourseService,
    DeckImportService, DeckService, DiscussionService, ExamService, InternRequestService,
    NetworkControlService, ScheduleService, SchoolAccess, SchoolAiService, StudentImportService,
    SuggestionService, TeacherAiService, TeacherImportService, TeachingService, ThemeService,
    UploadService, WrongQuestionService,
};

use crate::cache::Caches;

/// 注入到 handler 的全局状态：用例服务 + 一部分基础设施（静态目录）+ 进程内缓存。
#[derive(Clone)]
pub struct AppState {
    /// 就绪探针复用同一连接池，避免健康检查掩盖数据库不可用。
    pub db_ready: Arc<dyn Fn() -> infrastructure::db::pool::PoolReadyFuture + Send + Sync>,
    pub auth: Arc<AuthService>,
    pub account_closures: Arc<AccountClosureService>,
    pub intern_requests: Arc<InternRequestService>,
    pub courses: Arc<CourseService>,
    pub uploads: Arc<UploadService>,
    pub teaching: Arc<TeachingService>,
    pub deck: Arc<DeckService>,
    /// PPTX 导入：解析演示文稿并组装成课件块（不直接落库）
    pub deck_import: Arc<DeckImportService>,
    pub discussion: Arc<DiscussionService>,
    /// AI 解题分析：管理员控接口配置，学生按题取分析
    pub ai: Arc<AiService>,
    /// 学校级 AI 配置与出题；授权由学校成员角色决定。
    pub school_ai: Arc<SchoolAiService>,
    /// 教师个人 AI / 本地 Agent 辅助课件制作
    pub teacher_ai: Arc<TeacherAiService>,
    /// 上网控制：交换机/路由器侧 Agent 轮询策略与教师下发规则
    pub network: Arc<NetworkControlService>,
    /// 考试：设置 / 试卷识别 / 倒计时作答 / 成绩
    pub exams: Arc<ExamService>,
    /// 错题本：学生查看/移除/自主录入；自动入本在课件与考试判分时写入
    pub wrong_questions: Arc<WrongQuestionService>,
    /// 成绩台账：写入（在线自动/线下导入）、排名与进退步分析
    pub grades: Arc<application::GradeService>,
    /// 全校学生名册：Excel 导入 + 管理员审批
    pub students: Arc<StudentImportService>,
    /// 第五章五子棋：按课程名册配对、邀请与对局（规则在 domain::gomoku）
    pub gomoku: Arc<application::GomokuService>,
    /// 管理员 Excel 批量导入教师
    pub teacher_imports: Arc<TeacherImportService>,
    /// 课程转让：教师发起 + 管理员审批
    pub transfers: Arc<application::TransferService>,
    /// 教师课表：Excel/图片上传与上课提醒
    pub schedules: Arc<ScheduleService>,
    /// 教师证书库：图片/PDF 分类存放与原文件下载
    pub certificates: Arc<CertificateService>,
    /// 教师端界面主题：自定义背景图、铺法与遮罩
    pub themes: Arc<ThemeService>,
    /// 教师建议：提交给管理员并标记处理
    pub suggestions: Arc<SuggestionService>,
    /// 管理员显式管理课程名册/OJ 身份、班级映射及受控同步的应用用例。
    pub oj_mappings: Arc<application::OjMappingService>,
    /// 管理员显式配置教师学科资质与平台模块能力。
    pub platform_capabilities: Arc<application::platform_capability::PlatformCapabilityService>,
    /// 平台原生编程题库；题目所有者取自当前平台教师会话。
    pub programming: Arc<application::programming::ProgrammingService>,
    /// 学校成员与角色：授权依据目标学校的 school_admin 角色，不信任客户端租户。
    pub school_memberships: Arc<application::school_membership::SchoolMembershipService>,
    /// 统一学校管理上下文，所有 school_id 范围接口都必须重新校验。
    pub school_access: Arc<SchoolAccess>,
    /// 登录 IP 白名单：学校申请/平台审批/直加与动态生效。
    pub login_ip_whitelists: Arc<application::LoginIpWhitelistService>,
    /// 与登录限流器共享的白名单快照，审批/直加/移除后原地刷新。
    pub login_ip_allowlist: crate::ratelimit::SharedIpAllowlist,
    pub static_dir: Arc<std::path::PathBuf>,
    pub max_upload_bytes: usize,
    /// 上传并发闸门：限制同时流式落盘的任务数，防并发上传耗尽临时磁盘或句柄
    pub upload_gate: Arc<tokio::sync::Semaphore>,
    /// 学生端高频读的响应缓存（投屏 / 讨论区 / 课时 / 课程列表）
    pub caches: Arc<Caches>,
    /// true = 身份相关接口必须带学生 token（关闭匿名自报通道）
    pub require_student_login: bool,
    /// TLS 监听端口：直连 HTTPS（无代理）时据此给会话 cookie 加 Secure
    pub tls_port: u16,
}
