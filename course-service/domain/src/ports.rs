use async_trait::async_trait;

use crate::course::CourseId;
use crate::error::{DomainError, DomainResult};
use crate::file::RelativePath;
use crate::schedule::ScheduleEntry;
use crate::student::StudentRow;
use crate::user::{PasswordHash, Role, TeacherSeed, UserId};
/// 口令加密端口：领域只关心“能加、能验”，具体算法在基础设施层。
pub trait PasswordHasher: Send + Sync {
    fn hash(&self, raw: &str) -> DomainResult<PasswordHash>;
    fn verify(&self, raw: &str, hashed: &PasswordHash) -> bool;
}

/// 高熵设备密钥的指纹端口：只用于等值查找，不做口令暴力破解防护。
/// 领域不关心 SHA-256/SM3 等具体算法，由基础设施实现。
pub trait SecretFingerprint: Send + Sync {
    fn fingerprint(&self, raw: &str) -> String;
}

/// 登录令牌端口。
#[derive(Debug, Clone)]
pub struct Claims {
    pub user_id: UserId,
    pub role: Role,
    /// 本次登录唯一的会话 ID，对应 user_session.sid
    pub session_id: String,
}

#[async_trait]
pub trait TokenIssuer: Send + Sync {
    fn issue(&self, claims: &Claims) -> DomainResult<String>;
    /// 按指定 TTL 签发：记住登录的设备需要比默认 12h 更长的有效期。
    /// 默认实现忽略 TTL，只有支持变长 TTL 的实现覆盖它。
    fn issue_with_ttl(&self, claims: &Claims, _ttl_secs: u64) -> DomainResult<String> {
        self.issue(claims)
    }
    fn verify(&self, token: &str) -> DomainResult<Claims>;
}

/// 上传输入：既保留小文件/内部导入的字节入口，也支持 HTTP multipart 流式写入。
/// 具体落在哪个盘由实现决定。
pub enum UploadInput {
    Bytes(bytes::Bytes),
}

/// 文件存储端口：接收字节或流，返回相对路径。
#[derive(Debug)]
pub struct StoredObject {
    pub relative_path: RelativePath,
    /// 原始字节数（展示给用户看的“文件大小”）
    pub size: i64,
    /// 磁盘实际占用（压缩后；未压缩 equals size）
    pub stored_size: i64,
    /// 是否 gzip 压缩存储
    pub compressed: bool,
    /// 原始内容 SHA-256，用于去重
    pub sha256: String,
}

#[async_trait]
pub trait FileStore: Send + Sync {
    /// 流式入口：按块读取、边读边哈希并写临时文件，最后原子发布；不得把整个文件收进内存。
    async fn put_stream<'a>(
        &self,
        teacher: &UserId,
        course: &CourseId,
        original_name: &str,
        body: futures_util::stream::BoxStream<'a, std::result::Result<bytes::Bytes, DomainError>>,
    ) -> DomainResult<StoredObject>;
    /// 落到 `teachers/<教师工号>/courses/<课程编号>/` 下；文本类可 gzip 压缩。
    /// 用 `Bytes` 而非 `Vec<u8>`：请求体本来就是共享缓冲区，传进来不该再复制一份。
    async fn put(
        &self,
        teacher: &UserId,
        course: &CourseId,
        original_name: &str,
        bytes: bytes::Bytes,
    ) -> DomainResult<StoredObject>;
    /// 教师级资产的流式入口。
    async fn put_teacher_asset_stream<'a>(
        &self,
        teacher: &UserId,
        scope: &str,
        original_name: &str,
        body: futures_util::stream::BoxStream<'a, std::result::Result<bytes::Bytes, DomainError>>,
    ) -> DomainResult<StoredObject>;
    /// 教师级资产（课表等）落到 `teachers/<教师工号>/<scope>/`，不依赖某门课程。
    async fn put_teacher_asset(
        &self,
        teacher: &UserId,
        scope: &str,
        original_name: &str,
        bytes: bytes::Bytes,
    ) -> DomainResult<StoredObject>;
    /// 若同一课程里已有相同内容（同 sha256），直接复用已有相对路径，不重复占盘
    async fn find_duplicate(
        &self,
        teacher: &UserId,
        course: &CourseId,
        sha256: &str,
    ) -> DomainResult<Option<RelativePath>>;
    async fn read(&self, path: &RelativePath) -> DomainResult<Vec<u8>>;
    async fn remove(&self, path: &RelativePath) -> DomainResult<()>;
    /// 文件就在本地磁盘、且不需要解压时返回绝对路径。
    /// 大文件（视频/PDF）走流式下发，避免并发下载把整个文件读进内存。
    fn local_file(&self, _path: &RelativePath) -> Option<std::path::PathBuf> {
        None
    }
}

/// 试卷文本提取端口：把 Word(.docx)/纯文本试卷还原成逐行文字，
/// 具体的 zip/xml 细节属于基础设施适配器。图片识别走 AI 视觉端口，不在此。
pub trait PaperParser: Send + Sync {
    /// 返回试卷的纯文本（保留行结构，供启发式切题）。
    fn extract_text(&self, file_name: &str, bytes: &[u8]) -> DomainResult<String>;
}

/// 演示文稿解析端口：把 .pptx 还原成文本/图片/版面的中间模型。
/// python-pptx、zip、XML 等格式细节属于基础设施适配器，领域不感知。
pub trait PptxParser: Send + Sync {
    fn parse(&self, bytes: &[u8]) -> DomainResult<crate::pptx::ImportedDeck>;
}

/// 名册表格解析端口：领域只关心“从表格里得到校验过的行”，
/// xlsx/calamine 等文件格式细节属于基础设施适配器。
pub trait SheetParser: Send + Sync {
    /// 学生名册：表头「学号 / 姓名 / 入学年份 / 班级 / 学校」，返回归一化并校验过的行。
    /// 学校列供平台管理员直接导入使用；学校小管理员入口允许留空。
    fn parse_students(&self, file_name: &str, bytes: &[u8]) -> DomainResult<Vec<StudentRow>>;
    /// 教师名册：表头「工号 / 姓名 / 学校 / 初始密码」，工号与密码已按值对象规则校验
    fn parse_teachers(&self, file_name: &str, bytes: &[u8]) -> DomainResult<Vec<TeacherSeed>>;
    /// 成绩单：表头「学号 / 分数」必填，姓名/班级/满分/考试名称/科目/考试日期可选；
    /// 只做格式抽取，数值与日期合法性由应用层逐行校验并汇总错误行。
    fn parse_grades(
        &self,
        file_name: &str,
        bytes: &[u8],
    ) -> DomainResult<Vec<crate::grade::GradeSheetRow>>;
}

/// 课表表格解析端口：把 Excel 周视图/清单视图还原成节次。
/// xls/xlsx/calamine 这些格式细节只允许出现在基础设施层。
pub trait TimetableParser: Send + Sync {
    fn parse_timetable(&self, file_name: &str, bytes: &[u8]) -> DomainResult<Vec<ScheduleEntry>>;
}

/// 邮件发送端口：验证码/通知邮件；SMTP 细节在基础设施层。
#[async_trait]
pub trait Mailer: Send + Sync {
    async fn send(&self, to: &str, subject: &str, body: &str) -> DomainResult<()>;
}
