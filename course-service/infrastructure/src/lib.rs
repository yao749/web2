#![forbid(unsafe_code)]
//! 基础设施层：MySQL 仓储实现、BCrypt、JWT、本地文件存储、Excel 解析、AI 接口适配。
pub mod agent;
pub mod ai;
pub mod db;
pub mod mailer;
pub mod paper;
pub mod pptx;
pub mod security;
pub mod spreadsheet;
pub mod storage;
mod zip_guard;

pub use agent::HttpLocalAgent;
pub use ai::OpenAiAnalyzer;
pub use db::{
    ai_config_repo::MySqlAiConfigRepository,
    certificate_repo::MySqlCertificateRepository,
    class_repo::MySqlClassRepository,
    course_repo::MySqlCourseRepository,
    file_repo::MySqlCourseFileRepository,
    gomoku_repo::MySqlGomokuRepository,
    grade_repo::MySqlGradeRepository,
    network_repo::MySqlNetworkControlRepository,
    oj_mapping_repo::MySqlOjMappingRepository,
    pool::{connect, connect_with},
    schedule_repo::MySqlScheduleRepository,
    schema_guard::Manifest,
    school_ai_config_repo::MySqlSchoolAiConfigRepository,
    suggestion_repo::MySqlSuggestionRepository,
    teacher_repo::MySqlTeacherRepository,
    transfer_repo::MySqlTransferRepository,
};
pub use mailer::{DevMailer, SmtpMailer};
pub use paper::DocxPaperParser;
pub use pptx::PythonPptxParser;
pub use security::{BcryptHasher, JwtIssuer, Sha256Fingerprint, Sm3Hasher};
pub use spreadsheet::CalamineSheetParser;
pub use storage::LocalFileStore;
