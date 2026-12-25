//! 演示文稿解析适配器：调用 `tools/pptx_import.py`（python-pptx）把 .pptx
//! 还原成中间模型。
//!
//! 安全边界：
//!   - pptx 只当成数据被读取：解压、解析全部在 python 进程里完成，
//!     不执行文档内容、不跟随外部链接；
//!   - 进程序列固定（脚本路径来自配置，参数只有输入/输出路径），
//!     工作目录在系统临时目录，超时强制 kill；
//!   - 读回的图片名只允许纯文件名，杜绝 ../ 之类路径穿越。
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use domain::error::{DomainError, DomainResult};
use domain::ports::PptxParser;
use domain::pptx::{
    ImportedDeck, ImportedImage, ImportedItem, ImportedParagraph, ImportedPlaceholder, ImportedRun,
    ImportedSlide, ImportedTextBox, MAX_IMAGE_BYTES, MAX_ITEMS_PER_SLIDE, MAX_SLIDES,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const DEFAULT_TIMEOUT_SECS: u64 = 60;
const DEFAULT_CACHE_BYTES: usize = 64 * 1024 * 1024;
const MAX_JSON_BYTES: usize = 64 * 1024 * 1024;
const ZIP_MAGIC: [u8; 4] = [b'P', b'K', 0x03, 0x04];
const IMAGE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "bmp", "webp"];

/// 按 PPTX 原始字节的 SHA-256 缓存解析结果，只保存已脱敏的中间文档（文本/颜色/图片字节），
/// 不落盘、不保存原文件；重启自动清空，缓存大小由 `PPTX_CACHE_MB` 限制（默认 64MB，0=关闭）。
#[derive(Default)]
struct PptxCache {
    max_bytes: usize,
    used_bytes: usize,
    entries: HashMap<String, ImportedDeck>,
    order: VecDeque<String>,
}

impl PptxCache {
    fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            ..Default::default()
        }
    }

    fn get(&mut self, key: &str) -> Option<ImportedDeck> {
        let deck = self.entries.get(key)?.clone();
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.to_string());
        Some(deck)
    }

    fn put(&mut self, key: String, deck: ImportedDeck) {
        if self.max_bytes == 0 {
            return;
        }
        let size = estimate_deck_bytes(&deck);
        if size > self.max_bytes {
            return;
        }
        if self.entries.remove(&key).is_some() {
            self.used_bytes = self.used_bytes.saturating_sub(size);
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        while self.used_bytes + size > self.max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.entries.remove(&oldest) {
                self.used_bytes = self.used_bytes.saturating_sub(estimate_deck_bytes(&old));
            }
        }
        self.entries.insert(key.clone(), deck);
        self.order.push_back(key);
        self.used_bytes += size;
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

fn estimate_deck_bytes(deck: &ImportedDeck) -> usize {
    let mut size = 256 + 32 * deck.slides.len();
    for slide in &deck.slides {
        size += slide.title.as_ref().map_or(0, String::len);
        size += slide.background.as_ref().map_or(0, String::len);
        size += slide.notes.as_ref().map_or(0, String::len);
        size += slide.section.as_ref().map_or(0, String::len);
        for item in &slide.items {
            match item {
                ImportedItem::Text(tb) => {
                    size += 48;
                    for p in &tb.paragraphs {
                        size += 48;
                        for run in &p.runs {
                            size += 64 + run.text.len();
                            size += run.color.as_ref().map_or(0, String::len);
                        }
                    }
                }
                ImportedItem::Image(img) => size += 48 + img.bytes.len(),
                ImportedItem::Placeholder(p) => size += 48 + p.label.len(),
            }
        }
    }
    size
}

fn cache_key(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// python-pptx 适配器。除进程内解析缓存外无状态，可以在多请求间共享。
pub struct PythonPptxParser {
    python: String,
    script: PathBuf,
    timeout: Duration,
    cache: Mutex<PptxCache>,
}

impl PythonPptxParser {
    pub fn new(python: impl Into<String>, script: impl Into<PathBuf>, timeout_secs: u64) -> Self {
        Self::with_cache_bytes(python, script, timeout_secs, DEFAULT_CACHE_BYTES)
    }

    pub fn with_cache_bytes(
        python: impl Into<String>,
        script: impl Into<PathBuf>,
        timeout_secs: u64,
        cache_bytes: usize,
    ) -> Self {
        Self {
            python: python.into(),
            script: script.into(),
            timeout: Duration::from_secs(timeout_secs.max(5)),
            cache: Mutex::new(PptxCache::new(cache_bytes)),
        }
    }

    /// 环境变量：`PPTX_PYTHON`（默认 python）、`PPTX_IMPORT_SCRIPT`
    /// （默认 tools/pptx_import.py，相对服务工作目录）、`PPTX_TIMEOUT_SECS`、
    /// `PPTX_CACHE_MB`（默认 64，0=关闭内容哈希缓存）。
    pub fn from_env() -> Self {
        let python = std::env::var("PPTX_PYTHON").unwrap_or_else(|_| "python".to_string());
        let script = std::env::var("PPTX_IMPORT_SCRIPT")
            .unwrap_or_else(|_| "tools/pptx_import.py".to_string());
        let timeout = std::env::var("PPTX_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_TIMEOUT_SECS);
        let cache_bytes = std::env::var("PPTX_CACHE_MB")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .map(|mb| mb.saturating_mul(1024 * 1024))
            .unwrap_or(DEFAULT_CACHE_BYTES);
        Self::with_cache_bytes(python, script, timeout, cache_bytes)
    }

    fn run_python(&self, pptx: &Path, media: &Path, out: &Path) -> DomainResult<()> {
        let mut child = Command::new(&self.python)
            .arg(&self.script)
            .arg("--pptx")
            .arg(pptx)
            .arg("--media")
            .arg(media)
            .arg("--out")
            .arg(out)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                DomainError::invalid(format!(
                    "无法启动 PPT 解析器（python 未安装或路径不对）：{e}"
                ))
            })?;

        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let mut stdout = String::new();
                    let mut stderr = String::new();
                    if let Some(mut s) = child.stdout.take() {
                        let _ = s.read_to_string(&mut stdout);
                    }
                    if let Some(mut s) = child.stderr.take() {
                        let _ = s.read_to_string(&mut stderr);
                    }
                    if !status.success() {
                        // 脚本自己会把可读原因打到 stdout 的 JSON error 上
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(stdout.trim()) {
                            if let Some(msg) = v.get("error").and_then(|x| x.as_str()) {
                                return Err(DomainError::invalid(msg.to_string()));
                            }
                        }
                        let tail: String = stderr.chars().rev().take(400).collect::<String>();
                        let tail: String = tail.chars().rev().collect();
                        return Err(DomainError::invalid(format!(
                            "PPT 解析失败{}",
                            if tail.trim().is_empty() {
                                String::new()
                            } else {
                                format!("：{}", tail.trim())
                            }
                        )));
                    }
                    return Ok(());
                }
                Ok(None) => {
                    if started.elapsed() > self.timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(DomainError::invalid(format!(
                            "PPT 解析超时（{} 秒），请减少页数或图片后再试",
                            self.timeout.as_secs()
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => {
                    let _ = child.kill();
                    return Err(DomainError::invalid(format!("等待解析进程失败：{e}")));
                }
            }
        }
    }
}

impl PptxParser for PythonPptxParser {
    fn parse(&self, bytes: &[u8]) -> DomainResult<ImportedDeck> {
        if bytes.len() < 8 || bytes[..4] != ZIP_MAGIC {
            return Err(DomainError::invalid(
                "文件不是有效的 pptx（缺少 ZIP 头，可能已损坏或改了扩展名）",
            ));
        }
        let key = cache_key(bytes);
        if let Ok(mut cache) = self.cache.lock() {
            if let Some(deck) = cache.get(&key) {
                tracing::info!(
                    sha256 = %key,
                    slides = deck.slides.len(),
                    "PPTX 解析缓存命中，跳过重复解析"
                );
                return Ok(deck);
            }
        }
        let root = std::env::temp_dir().join(format!("cs_pptx_{}", uuid::Uuid::new_v4()));
        let media = root.join("media");
        std::fs::create_dir_all(&media)
            .map_err(|e| DomainError::invalid(format!("创建临时目录失败：{e}")))?;
        let result = (|| -> DomainResult<ImportedDeck> {
            let pptx = root.join("deck.pptx");
            std::fs::write(&pptx, bytes)
                .map_err(|e| DomainError::invalid(format!("写入临时文件失败：{e}")))?;
            let out = root.join("deck.json");
            self.run_python(&pptx, &media, &out)?;
            let meta =
                std::fs::metadata(&out).map_err(|_| DomainError::invalid("解析器没有产出结果"))?;
            if meta.len() as usize > MAX_JSON_BYTES {
                return Err(DomainError::invalid("解析结果过大，已中止导入"));
            }
            let raw_text = std::fs::read_to_string(&out)
                .map_err(|e| DomainError::invalid(format!("读取解析结果失败：{e}")))?;
            let raw: RawDeck = serde_json::from_str(&raw_text)
                .map_err(|e| DomainError::invalid(format!("解析结果格式错误：{e}")))?;
            raw.into_model(&media)
        })();
        let _ = std::fs::remove_dir_all(&root);
        if let Ok(ref deck) = result {
            if let Ok(mut cache) = self.cache.lock() {
                cache.put(key, deck.clone());
            }
        }
        result
    }
}

#[derive(Debug, Deserialize)]
struct RawDeck {
    #[serde(default)]
    width: i64,
    #[serde(default)]
    height: i64,
    #[serde(default)]
    slides: Vec<RawSlide>,
}

#[derive(Debug, Deserialize)]
struct RawSlide {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    background: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    section: Option<String>,
    #[serde(default)]
    items: Vec<RawItem>,
}

#[derive(Debug, Deserialize)]
struct RawItem {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    left: i64,
    #[serde(default)]
    top: i64,
    #[serde(default)]
    width: i64,
    #[serde(default)]
    height: i64,
    #[serde(default)]
    is_title: bool,
    #[serde(default)]
    paragraphs: Vec<RawParagraph>,
    #[serde(default)]
    path: String,
    #[serde(default)]
    ext: String,
    #[serde(default)]
    label: String,
}

#[derive(Debug, Deserialize)]
struct RawParagraph {
    #[serde(default)]
    level: u8,
    #[serde(default)]
    align: Option<String>,
    #[serde(default)]
    runs: Vec<RawRun>,
}

#[derive(Debug, Deserialize)]
struct RawRun {
    #[serde(default)]
    text: String,
    #[serde(default)]
    bold: bool,
    #[serde(default)]
    italic: bool,
    #[serde(default)]
    underline: bool,
    #[serde(default)]
    size_pt: Option<f32>,
    #[serde(default)]
    color: Option<String>,
}

fn safe_media_path(dir: &Path, name: &str) -> DomainResult<PathBuf> {
    let ok = !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && Path::new(name).components().count() == 1;
    if !ok {
        return Err(DomainError::invalid("解析器返回了非法图片路径"));
    }
    Ok(dir.join(name))
}

impl RawDeck {
    fn into_model(self, media: &Path) -> DomainResult<ImportedDeck> {
        let mut slides = Vec::new();
        for (si, slide) in self.slides.into_iter().enumerate() {
            if si >= MAX_SLIDES {
                break;
            }
            let mut items = Vec::new();
            for item in slide.items.into_iter().take(MAX_ITEMS_PER_SLIDE) {
                match item.kind.as_str() {
                    "text" => {
                        if let Some(tb) = item.into_text() {
                            items.push(ImportedItem::Text(tb));
                        }
                    }
                    "image" => {
                        let ext = item.ext.to_ascii_lowercase();
                        if !IMAGE_EXTS.contains(&ext.as_str()) {
                            continue;
                        }
                        let path = safe_media_path(media, &item.path)?;
                        let bytes = std::fs::read(&path)
                            .map_err(|_| DomainError::invalid("解析器产物缺少图片文件"))?;
                        if bytes.len() > MAX_IMAGE_BYTES {
                            continue;
                        }
                        items.push(ImportedItem::Image(ImportedImage {
                            left: item.left,
                            top: item.top,
                            width: item.width,
                            height: item.height,
                            ext,
                            bytes,
                        }));
                    }
                    "placeholder" => items.push(ImportedItem::Placeholder(ImportedPlaceholder {
                        left: item.left,
                        top: item.top,
                        label: item.label,
                    })),
                    _ => {}
                }
            }
            // 页内按版面从上到下、从左到右；脚本排过一次，组合形状展开后可能乱序，这里兜底。
            items.sort_by_key(|it| match it {
                ImportedItem::Text(t) => (t.top, t.left),
                ImportedItem::Image(i) => (i.top, i.left),
                ImportedItem::Placeholder(p) => (p.top, p.left),
            });
            slides.push(ImportedSlide {
                title: slide.title,
                background: slide.background,
                notes: slide.notes,
                section: slide.section.filter(|s| !s.trim().is_empty()),
                items,
            });
        }
        Ok(ImportedDeck {
            width_emu: self.width,
            height_emu: self.height,
            slides,
        })
    }
}

impl RawItem {
    fn into_text(self) -> Option<ImportedTextBox> {
        let paragraphs: Vec<ImportedParagraph> = self
            .paragraphs
            .into_iter()
            .map(|p| ImportedParagraph {
                level: p.level,
                align: p.align,
                runs: p
                    .runs
                    .into_iter()
                    .filter(|r| !r.text.is_empty())
                    .map(|r| ImportedRun {
                        text: r.text,
                        bold: r.bold,
                        italic: r.italic,
                        underline: r.underline,
                        size_pt: r.size_pt,
                        color: r.color,
                    })
                    .collect(),
            })
            .filter(|p| !p.runs.is_empty())
            .collect();
        if paragraphs.is_empty() {
            return None;
        }
        Some(ImportedTextBox {
            left: self.left,
            top: self.top,
            width: self.width,
            height: self.height,
            is_title: self.is_title,
            paragraphs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_zip_bytes() {
        let parser = PythonPptxParser::new("python", "tools/pptx_import.py", 10);
        let err = parser.parse(b"not a pptx").unwrap_err();
        assert!(format!("{err}").contains("pptx"));
    }

    #[test]
    fn media_path_must_be_plain_file_name() {
        let dir = Path::new("/tmp/x");
        assert!(safe_media_path(dir, "m0001.png").is_ok());
        assert!(safe_media_path(dir, "../evil.png").is_err());
        assert!(safe_media_path(dir, "a/b.png").is_err());
        assert!(safe_media_path(dir, "").is_err());
    }

    fn sample_deck(marker: u8, image_bytes: usize) -> ImportedDeck {
        ImportedDeck {
            width_emu: 12_192_000,
            height_emu: 6_858_000,
            slides: vec![ImportedSlide {
                title: Some("缓存测试".to_string()),
                items: vec![ImportedItem::Image(ImportedImage {
                    left: 1,
                    top: 2,
                    width: 3,
                    height: 4,
                    ext: "png".to_string(),
                    bytes: vec![marker; image_bytes],
                })],
                ..Default::default()
            }],
        }
    }

    #[test]
    fn cache_evicts_least_recently_used_first() {
        let one = estimate_deck_bytes(&sample_deck(1, 1000));
        let mut cache = PptxCache::new(one * 2 + 16);
        cache.put("a".to_string(), sample_deck(1, 1000));
        cache.put("b".to_string(), sample_deck(2, 1000));
        assert_eq!(cache.len(), 2);
        assert!(cache.get("a").is_some(), "命中 a 后应刷新其最近使用顺序");
        cache.put("c".to_string(), sample_deck(3, 1000));
        assert_eq!(cache.len(), 2);
        assert!(cache.get("b").is_none(), "最久未使用的 b 应被淘汰");
        assert!(cache.get("a").is_some());
        assert!(cache.get("c").is_some());
    }

    #[test]
    fn cache_hit_skips_python_and_returns_same_deck() {
        let parser = PythonPptxParser::with_cache_bytes(
            "definitely-missing-python-for-cache-test",
            "definitely-missing-script.py",
            5,
            DEFAULT_CACHE_BYTES,
        );
        let bytes = b"PK\x03\x04test-bytes";
        let deck = sample_deck(7, 64);
        let key = cache_key(bytes);
        parser.cache.lock().unwrap().put(key.clone(), deck.clone());
        let got = parser.parse(bytes).expect("缓存命中不应启动 Python");
        assert_eq!(got.width_emu, deck.width_emu);
        assert_eq!(got.slides.len(), 1);
        match &got.slides[0].items[0] {
            ImportedItem::Image(img) => assert_eq!(img.bytes, vec![7; 64]),
            _ => panic!("应还原图片"),
        }
    }

    #[test]
    fn different_bytes_do_not_share_cache_and_failures_are_not_cached() {
        let parser = PythonPptxParser::with_cache_bytes(
            "definitely-missing-python-for-cache-test",
            "definitely-missing-script.py",
            5,
            DEFAULT_CACHE_BYTES,
        );
        let bytes = b"PK\x03\x04first";
        let other = b"PK\x03\x04second";
        parser
            .cache
            .lock()
            .unwrap()
            .put(cache_key(other), sample_deck(9, 8));
        assert!(parser.parse(bytes).is_err(), "不同内容不能误命中另一份缓存");
        assert_eq!(
            parser.cache.lock().unwrap().len(),
            1,
            "失败结果不得写入缓存"
        );
    }

    #[test]
    fn oversized_deck_is_not_cached() {
        let mut cache = PptxCache::new(128);
        cache.put("big".to_string(), sample_deck(1, 4096));
        assert_eq!(cache.len(), 0);
        assert_eq!(cache.used_bytes, 0);
    }
}
