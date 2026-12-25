use chrono::{DateTime, Utc};
use std::path::Path;

use crate::course::CourseId;
use crate::error::{DomainError, DomainResult};

/// 课件类型：决定前端能不能在线预览。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Pdf,
    Image,
    Video,
    Text,
    /// 单文件网页（.html/.htm），上传后可在浏览器里直接打开
    Html,
    Office,
    Archive,
    Other,
}

impl FileKind {
    pub fn from_name(name: &str) -> Self {
        let ext = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "pdf" => FileKind::Pdf,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" => FileKind::Image,
            "mp4" | "webm" | "ogg" | "mov" => FileKind::Video,
            "txt" | "md" | "csv" | "json" | "pro" | "py" | "log" => FileKind::Text,
            "html" | "htm" => FileKind::Html,
            "ppt" | "pptx" | "doc" | "docx" | "xls" | "xlsx" => FileKind::Office,
            "zip" | "rar" | "7z" => FileKind::Archive,
            _ => FileKind::Other,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            FileKind::Pdf => "pdf",
            FileKind::Image => "image",
            FileKind::Video => "video",
            FileKind::Text => "text",
            FileKind::Html => "html",
            FileKind::Office => "office",
            FileKind::Archive => "archive",
            FileKind::Other => "other",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "pdf" => FileKind::Pdf,
            "image" => FileKind::Image,
            "video" => FileKind::Video,
            "text" => FileKind::Text,
            "html" => FileKind::Html,
            "office" => FileKind::Office,
            "archive" => FileKind::Archive,
            _ => FileKind::Other,
        }
    }
}

/// 相对路径值对象：统一用 `/` 分隔，禁止绝对路径和 `..`。
/// 存进数据库的就是这个相对路径，磁盘根目录由配置决定（换机器不改数据）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelativePath(String);

impl RelativePath {
    pub fn new(raw: &str) -> DomainResult<Self> {
        let s = raw.trim().replace('\\', "/");
        if s.is_empty() || s.len() > 255 {
            return Err(DomainError::invalid("文件路径不合法"));
        }
        if s.starts_with('/') || s.contains(':') {
            return Err(DomainError::invalid("文件路径必须是相对路径"));
        }
        if s.split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        {
            return Err(DomainError::invalid("文件路径不能包含空段、. 或 .."));
        }
        Ok(RelativePath(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for RelativePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_categories_keep_internal_courseware_distinct() {
        assert_eq!(CourseFile::normalize_category("courseware"), "courseware");
        assert_eq!(CourseFile::normalize_category(" plan "), "plan");
        assert_eq!(CourseFile::normalize_category("material"), "material");
        assert_eq!(CourseFile::normalize_category("unknown"), "material");
    }

    #[test]
    fn relative_path_rejects_traversal_and_absolute() {
        assert!(RelativePath::new("../../etc/passwd").is_err());
        assert!(RelativePath::new("teachers/../secret").is_err());
        assert!(RelativePath::new("C:\\windows\\system32").is_err());
        assert!(RelativePath::new("/etc/passwd").is_err());
        assert!(RelativePath::new("teachers/t1/courses/c1/a.txt").is_ok());
    }

    #[test]
    fn safe_name_strips_paths_and_blocks_executables() {
        assert_eq!(
            CourseFile::safe_name("../../webshell.php")
                .unwrap_err()
                .to_string(),
            "禁止上传可执行程序、脚本或网页木马类文件"
        );
        assert!(CourseFile::safe_name("evil.EXE").is_err());
        assert_eq!(
            CourseFile::safe_name("../上课材料.pdf").unwrap(),
            "上课材料.pdf"
        );
    }
}

/// 课件/证照等上传入口统一拒绝的后缀：服务端不执行上传文件，
/// 但仍不让 PE、脚本宿主、Java/.NET Web 容器、网页木马进入存储与分发链路。
const BLOCKED_UPLOAD_EXTS: &[&str] = &[
    "exe", "dll", "msi", "scr", "com", "pif", "cpl", "ocx", "sys", "drv", "lnk", "ps1", "psm1",
    "bat", "cmd", "vbs", "vbe", "wsf", "wsh", "hta", "jar", "war", "class", "php", "php3", "php4",
    "php5", "phtml", "phar", "jsp", "jspx", "asp", "aspx", "ashx", "asmx", "so",
];

/// 课件实体。
#[derive(Debug, Clone)]
pub struct CourseFile {
    pub id: String,
    pub course_id: CourseId,
    pub original_name: String,
    pub stored_path: RelativePath,
    pub size: i64,
    pub kind: FileKind,
    /// 分类：`material` = 普通资料；`plan` = 教案；`courseware` = 章节课件内部资源
    pub category: String,
    /// 原始内容 SHA-256（同一课程内相同内容只落一份磁盘）
    pub sha256: Option<String>,
    /// 磁盘上是否 gzip 压缩存储
    pub compressed: bool,
    /// 磁盘实际占用（压缩后字节数；未压缩时为 None）
    pub stored_size: Option<i64>,
    pub visible: bool,
    pub created_at: DateTime<Utc>,
}

impl CourseFile {
    /// 展示用安全文件名：去掉路径分隔符与控制字符，保留原始名。
    /// 同时拒绝可执行/脚本型后缀：服务端从不执行上传内容，这里再做一层，
    /// 避免把 webshell、PE、快捷方式等恶意文件当课件保管和分发。
    pub fn safe_name(raw: &str) -> DomainResult<String> {
        let name = raw
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('.')
            .to_string();
        let filtered: String = name
            .chars()
            .map(|c| match c {
                '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
                c if c.is_control() => '_',
                c => c,
            })
            .collect();
        let filtered = filtered.trim().to_string();
        if filtered.is_empty() {
            return Err(DomainError::invalid("文件名不能为空"));
        }
        let ext = Path::new(&filtered)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if BLOCKED_UPLOAD_EXTS.contains(&ext.as_str()) {
            return Err(DomainError::invalid(
                "禁止上传可执行程序、脚本或网页木马类文件",
            ));
        }
        Ok(filtered.chars().take(120).collect())
    }

    pub fn max_upload_size() -> i64 {
        300 * 1024 * 1024
    }

    /// 普通资料、教师私有教案和章节课件内部资源分别归类。
    pub fn normalize_category(raw: &str) -> String {
        match raw.trim() {
            "plan" => "plan".to_string(),
            "courseware" => "courseware".to_string(),
            _ => "material".to_string(),
        }
    }

    pub fn is_plan(&self) -> bool {
        self.category == "plan"
    }
}
