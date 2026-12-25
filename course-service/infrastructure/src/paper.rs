//! 试卷文本提取适配器：.docx 走 zip 解包读 word/document.xml，.txt/.md 直接读。
//! 只做「还原逐行文字」，切题启发式在应用层；图片识别走 AI 视觉端口。
use std::io::Read;

use domain::error::{DomainError, DomainResult};
use domain::ports::PaperParser;

pub struct DocxPaperParser;

/// docx 正文 XML 解压上限：正常试卷几 MB，超过 32MB 视为异常/炸弹。
const MAX_DOCX_XML_BYTES: u64 = 32 * 1024 * 1024;

impl DocxPaperParser {
    fn docx_text(bytes: &[u8]) -> DomainResult<String> {
        crate::zip_guard::ensure_zip_budget(bytes, MAX_DOCX_XML_BYTES, 2048)?;
        let cursor = std::io::Cursor::new(bytes);
        let mut zip = zip::ZipArchive::new(cursor)
            .map_err(|_| DomainError::invalid("无法读取 .docx（文件损坏或不是 docx）"))?;
        let mut xml = String::new();
        {
            let mut f = zip
                .by_name("word/document.xml")
                .map_err(|_| DomainError::invalid("docx 里缺少正文（word/document.xml）"))?;
            let mut limited = f.by_ref().take(MAX_DOCX_XML_BYTES + 1);
            limited
                .read_to_string(&mut xml)
                .map_err(|e| DomainError::internal(e.to_string()))?;
            if xml.len() as u64 > MAX_DOCX_XML_BYTES {
                return Err(DomainError::invalid("docx 正文超过 32MB，已拒绝解析"));
            }
        }
        // 段落 / 换行 / 制表符先转成可见分隔，再剥掉所有 XML 标签
        let xml = xml
            .replace("</w:p>", "\n")
            .replace("<w:tab/>", " ")
            .replace("<w:tab />", " ")
            .replace("<w:br/>", "\n")
            .replace("<w:br />", "\n");
        let mut out = String::with_capacity(xml.len() / 4);
        let mut in_tag = false;
        for c in xml.chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                _ if !in_tag => out.push(c),
                _ => {}
            }
        }
        Ok(out
            .replace('\u{feff}', "")
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'"))
    }
}

impl PaperParser for DocxPaperParser {
    fn extract_text(&self, file_name: &str, bytes: &[u8]) -> DomainResult<String> {
        let ext = std::path::Path::new(file_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "docx" => Self::docx_text(bytes),
            "txt" | "md" => Ok(String::from_utf8_lossy(bytes)
                .trim_start_matches('\u{feff}')
                .to_string()),
            "doc" => Err(DomainError::invalid(
                "老版 .doc 不支持，请在 Word 里另存为 .docx 再上传",
            )),
            _ => Err(DomainError::invalid(
                "试卷仅支持 .docx / .txt / .md；图片请直接走图片识别",
            )),
        }
    }
}
