//! 课件导入用例：把 .pptx 变成平台原生课件结构（deck v2）。
//!
//! 分工：
//!   - 解析交给 `PptxParser` 端口（基础设施层用 python-pptx 实现），
//!     这里只拿「文本 / 图片 / 位置」这种与格式无关的中间模型；
//!   - 组装成块、识别选择题与答案、还原左右分栏、按节拆分、
//!     把图片换成平台文件 URL 是本层的事；
//!   - 不生成 HTML：教师在前端确认后走原有保存流程，
//!     教师版/学生版 HTML 仍由同一个渲染器产出，避免两套排版逻辑。

use std::collections::HashMap;
use std::sync::Arc;

use bytes::Bytes;
use domain::course::CourseId;
use domain::error::{DomainError, DomainResult};
use domain::pptx::{
    ImportedDeck, ImportedItem, ImportedParagraph, ImportedSlide, ImportedTextBox, MAX_IMAGES,
    MAX_SLIDES,
};
use domain::repository::CourseRepository;
use domain::user::TeacherAccount;
use serde_json::{json, Map, Value};

use crate::deck::parse_deck_json;
use crate::upload::{UploadCommand, UploadService};

/// 上传的 pptx 上限。演示文稿通常几 MB，32MB 足够覆盖带图的大课件，
/// 同时避免把解析进程拖到超时。
pub const MAX_PPTX_BYTES: usize = 32 * 1024 * 1024;
const DEFAULT_THEME_FONT: &str =
    "system-ui, -apple-system, 'Segoe UI', 'Microsoft YaHei', sans-serif";
const PT_TO_PX: f32 = 1.333;

pub struct DeckImportService {
    courses: Arc<dyn CourseRepository>,
    uploads: Arc<UploadService>,
    parser: Arc<dyn domain::ports::PptxParser>,
}

/// 一份组装好的课件文档（整份导入 = 1 份；按节拆分 = N 份）。
pub struct ImportedDeckDoc {
    pub title: String,
    pub doc: Value,
    pub summary: ImportSummary,
}

/// 导入结果：前端拿到 doc 后直接进编辑器（或批量保存），确认无误再落库。
pub struct DeckImportOutcome {
    pub decks: Vec<ImportedDeckDoc>,
}

#[derive(Debug, Default, Clone)]
pub struct ImportSummary {
    pub pages: usize,
    pub texts: usize,
    pub images: usize,
    pub questions: usize,
    pub notes: usize,
    pub skipped: usize,
    /// 还原出的左右分栏数
    pub columns: usize,
}

impl DeckImportService {
    pub fn new(
        courses: Arc<dyn CourseRepository>,
        uploads: Arc<UploadService>,
        parser: Arc<dyn domain::ports::PptxParser>,
    ) -> Self {
        Self {
            courses,
            uploads,
            parser,
        }
    }

    /// 解析 pptx 并组装成课件文档；不落库，由教师确认后保存。
    /// `split=true` 时按 PPT 的「节」拆成多份课件（没有节就退回整份）。
    pub async fn import(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        file_name: &str,
        bytes: Bytes,
        split: bool,
    ) -> DomainResult<DeckImportOutcome> {
        if bytes.is_empty() {
            return Err(DomainError::invalid("上传的文件是空的"));
        }
        if bytes.len() > MAX_PPTX_BYTES {
            return Err(DomainError::invalid("PPT 文件太大（上限 32MB）"));
        }
        let lower = file_name.trim().to_ascii_lowercase();
        if lower.ends_with(".pptm") {
            return Err(DomainError::invalid(
                "不支持带宏的 .pptm，请另存为 .pptx 再导入",
            ));
        }
        if !lower.ends_with(".pptx") {
            return Err(DomainError::invalid(
                "只支持 .pptx 文件（.ppt 请先另存为 .pptx）",
            ));
        }

        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }

        // 解析是 CPU/IO 混合活，放到阻塞线程池，别占着 async worker。
        let parser = self.parser.clone();
        let raw = tokio::task::spawn_blocking(move || parser.parse(&bytes))
            .await
            .map_err(|e| DomainError::invalid(format!("解析任务失败：{e}")))??;

        if raw.slides.is_empty() {
            return Err(DomainError::invalid("这个 PPT 里没有可导入的页面"));
        }
        if raw.slides.len() > MAX_SLIDES {
            return Err(DomainError::invalid(format!(
                "页数太多（{} 页，上限 {MAX_SLIDES} 页），请拆分后再导入",
                raw.slides.len()
            )));
        }

        // 图片先落成课程文件，块里只放平台 URL：和「插入素材」走同一套存储与鉴权。
        let mut urls: HashMap<(usize, usize), String> = HashMap::new();
        let mut uploaded = 0usize;
        for (si, slide) in raw.slides.iter().enumerate() {
            for (ii, item) in slide.items.iter().enumerate() {
                let ImportedItem::Image(img) = item else {
                    continue;
                };
                if uploaded >= MAX_IMAGES {
                    return Err(DomainError::invalid(format!(
                        "图片太多（上限 {MAX_IMAGES} 张），请精简后再导入"
                    )));
                }
                uploaded += 1;
                let ext = if img.ext.eq_ignore_ascii_case("jpeg") {
                    "jpg"
                } else {
                    img.ext.as_str()
                };
                let file = self
                    .uploads
                    .upload(
                        teacher,
                        UploadCommand {
                            course_id: course_id.to_string(),
                            file_name: format!("课件插图-{:02}-{:02}.{}", si + 1, ii + 1, ext),
                            bytes: Bytes::from(img.bytes.clone()),
                            category: "material".to_string(),
                        },
                    )
                    .await?;
                urls.insert((si, ii), format!("/api/files/{}/raw", file.id));
            }
        }

        let base_title = lesson_title_from(file_name);
        let ranges: Vec<(Option<String>, std::ops::Range<usize>)> = if split {
            section_ranges(&raw.slides)
                .into_iter()
                .map(|(name, r)| (name.map(|s| s.to_string()), r))
                .collect()
        } else {
            vec![(None, 0..raw.slides.len())]
        };
        let mut decks = Vec::new();
        for (section, range) in ranges {
            let title = match &section {
                Some(sec) => format!("{base_title} · {sec}").chars().take(80).collect(),
                None => base_title.clone(),
            };
            let (doc, summary) = build_doc_range(&raw, range, &title, &urls);
            // 用课件/考试共用的解析器兜底：结构坏了宁可报错，也不要存进库。
            parse_deck_json(&doc.to_string())?;
            decks.push(ImportedDeckDoc {
                title,
                doc,
                summary,
            });
        }
        Ok(DeckImportOutcome { decks })
    }
}

/// 按「节起点」把页序列切成连续区间；没有节就整份一个区间。
fn section_ranges(slides: &[ImportedSlide]) -> Vec<(Option<&str>, std::ops::Range<usize>)> {
    let mut starts: Vec<usize> = vec![0];
    for (i, s) in slides.iter().enumerate() {
        if i > 0 && s.section.as_deref().is_some_and(|t| !t.trim().is_empty()) {
            starts.push(i);
        }
    }
    let mut out = Vec::new();
    for (k, &start) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(slides.len());
        if start >= end {
            continue;
        }
        let name = slides[start]
            .section
            .as_deref()
            .filter(|t| !t.trim().is_empty());
        out.push((name, start..end));
    }
    out
}

/// 文件名 → 课件标题（去掉扩展名、压缩空白、限长）。
pub fn lesson_title_from(file_name: &str) -> String {
    let stem = file_name
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(file_name);
    let cleaned: String = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return "导入的课件".to_string();
    }
    cleaned.chars().take(80).collect()
}

fn block_id() -> String {
    format!("b{}", uuid::Uuid::new_v4().simple())
}

fn page_id() -> String {
    format!("p{}", uuid::Uuid::new_v4().simple())
}

fn clamp_px(pt: Option<f32>, fallback: f32) -> i64 {
    let px = pt.map(|p| p * PT_TO_PX).unwrap_or(fallback);
    (px.round() as i64).clamp(10, 72)
}

/// 行内格式 → 渲染器支持的轻量标记（`**粗**`、`*斜*`、`__下划线__`）。
/// 原文里的单星号先换成全角，避免被当成标记弄乱排版。
fn rich_text(p: &ImportedParagraph) -> String {
    let mut out = String::new();
    for r in &p.runs {
        let mut t = r.text.replace('*', "＊");
        if r.bold {
            t = format!("**{t}**");
        }
        if r.italic {
            t = format!("*{t}*");
        }
        if r.underline {
            t = format!("__{t}__");
        }
        out.push_str(&t);
    }
    out
}

fn text_of(tb: &ImportedTextBox) -> String {
    let joined = tb
        .paragraphs
        .iter()
        .map(rich_text)
        .filter(|p| !p.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let mut s = joined.trim().to_string();
    if s.chars().count() > domain::pptx::MAX_TEXT_CHARS {
        s = s.chars().take(domain::pptx::MAX_TEXT_CHARS).collect();
        s.push('…');
    }
    s
}

/// 识别「A. / B. / C. / D.」这种选择题排版。
/// 保守策略：选项必须集中在文本尾部、至少 3 项、字母递增，否则原样保留文字。
fn option_line(line: &str) -> Option<(char, String)> {
    let t = line.trim();
    let t = t
        .strip_prefix('（')
        .or_else(|| t.strip_prefix('('))
        .unwrap_or(t);
    let mut chars = t.chars();
    let letter = chars.next()?;
    if !letter.is_ascii_uppercase() {
        return None;
    }
    let rest = chars.as_str();
    let sep = rest.chars().next()?;
    if !matches!(sep, '.' | '．' | '、' | ')' | '）' | ':' | '：' | ' ') {
        return None;
    }
    let body = rest[sep.len_utf8()..].trim();
    if body.is_empty() {
        return None;
    }
    Some((letter, body.to_string()))
}

struct Choice {
    stem: String,
    options: Vec<String>,
    /// 选项对应的段落下标（用于颜色/加粗启发式）
    para_idx: Vec<usize>,
}

/// 在「纯文本段落」上识别选择题（不带富文本标记，避免 ** 干扰字母判断）。
fn detect_choice(tb: &ImportedTextBox, page_title: &str) -> Option<Choice> {
    let lines: Vec<(usize, String)> = tb
        .paragraphs
        .iter()
        .enumerate()
        .map(|(i, p)| (i, p.plain_text().trim().to_string()))
        .filter(|(_, t)| !t.is_empty())
        .collect();
    if lines.len() < 4 {
        return None;
    }
    let start = (0..lines.len()).find(|&i| {
        let tail = &lines[i..];
        tail.len() >= 3 && tail.iter().all(|(_, t)| option_line(t).is_some())
    })?;
    let mut letters = Vec::new();
    let mut options = Vec::new();
    let mut para_idx = Vec::new();
    for (pi, line) in &lines[start..] {
        let (letter, body) = option_line(line)?;
        letters.push(letter);
        options.push(body);
        para_idx.push(*pi);
    }
    if options.len() < 3 || options.len() > 8 {
        return None;
    }
    if !letters.windows(2).all(|w| w[0] < w[1]) {
        return None;
    }
    let stem = lines[..start]
        .iter()
        .map(|(_, t)| t.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let stem = if stem.trim().is_empty() {
        page_title.trim().to_string()
    } else {
        stem
    };
    if stem.is_empty() {
        return None;
    }
    Some(Choice {
        stem,
        options,
        para_idx,
    })
}

/// 从「答案：B」这类标注里取选项下标（容忍 ：: 是 为 括号 空格）。
fn answer_from_text(text: &str, n: usize) -> Option<usize> {
    for key in ["正确答案", "答案"] {
        let mut from = 0;
        while let Some(pos) = text[from..].find(key) {
            let tail = &text[from + pos + key.len()..];
            for c in tail.chars().take(8) {
                if c.is_ascii_alphabetic() {
                    let idx = (c.to_ascii_uppercase() as u8 - b'A') as usize;
                    if idx < n {
                        return Some(idx);
                    }
                    break;
                }
                if !(c.is_whitespace()
                    || matches!(c, '：' | ':' | '是' | '为' | '（' | '(' | '【' | '['))
                {
                    break;
                }
            }
            from += pos + key.len();
        }
    }
    None
}

fn para_color(p: &ImportedParagraph) -> Option<String> {
    let mut pairs: Vec<(String, usize)> = Vec::new();
    for r in &p.runs {
        if let Some(c) = &r.color {
            let c = c.to_uppercase();
            match pairs.iter_mut().find(|(k, _)| *k == c) {
                Some((_, n)) => *n += r.text.chars().count().max(1),
                None => pairs.push((c, r.text.chars().count().max(1))),
            }
        }
    }
    pairs.into_iter().max_by_key(|(_, n)| *n).map(|(c, _)| c)
}

/// 正确答案启发式：显式标注 > 对勾 > 颜色区分 > 唯一加粗 > 默认 A。
/// 返回（下标, 依据说明）；依据会写进教师提示，提醒核对。
fn guess_answer(
    tb: &ImportedTextBox,
    choice: &Choice,
    notes: Option<&str>,
) -> (usize, &'static str) {
    let n = choice.options.len();
    if let Some(notes) = notes {
        if let Some(i) = answer_from_text(notes, n) {
            return (i, "备注里标注了答案");
        }
    }
    if let Some(i) = answer_from_text(&choice.stem, n) {
        return (i, "题干里标注了答案");
    }
    let marked: Vec<usize> = choice
        .options
        .iter()
        .enumerate()
        .filter(|(_, o)| o.contains(['✔', '✓', '√']))
        .map(|(i, _)| i)
        .collect();
    if marked.len() == 1 {
        return (marked[0], "选项带对勾标记");
    }
    let colors: Vec<Option<String>> = choice
        .para_idx
        .iter()
        .map(|&i| para_color(&tb.paragraphs[i]))
        .collect();
    let color_candidates: Vec<usize> = (0..n)
        .filter(|&i| {
            colors[i]
                .as_ref()
                .is_some_and(|c| (0..n).all(|j| j == i || colors[j].as_ref() != Some(c)))
        })
        .collect();
    if color_candidates.len() == 1 {
        return (color_candidates[0], "选项颜色与众不同");
    }
    let bolds: Vec<bool> = choice
        .para_idx
        .iter()
        .map(|&i| tb.paragraphs[i].runs.iter().any(|r| r.bold))
        .collect();
    let bold_candidates: Vec<usize> = (0..n).filter(|&i| bolds[i]).collect();
    if bold_candidates.len() == 1 {
        return (bold_candidates[0], "选项唯一加粗");
    }
    (0, "未识别到答案标记，默认 A")
}

fn text_block(
    tb: &ImportedTextBox,
    page_title: &str,
    notes: Option<&str>,
) -> (Vec<Value>, usize, usize) {
    let text = text_of(tb);
    if text.is_empty() {
        return (Vec::new(), 0, 0);
    }
    let size = clamp_px(tb.dominant_size_pt(), if tb.is_title { 30.0 } else { 20.0 });
    let align = tb.dominant_align();
    let color = tb.dominant_color();

    if !tb.is_title {
        if let Some(choice) = detect_choice(tb, page_title) {
            let (answer, reason) = guess_answer(tb, &choice, notes);
            let letter = (b'A' + answer as u8) as char;
            let note = json!({
                "id": block_id(),
                "type": "note",
                "text": format!(
                    "导入提示：本页识别为选择题，答案暂定为 {letter}（{reason}），请核对后再用于学生作答。"
                ),
                "teacherOnly": true,
                "style": { "size": 14 },
            });
            let question = json!({
                "id": block_id(),
                "type": "single",
                "q": choice.stem,
                "options": choice.options,
                "answer": answer,
                "style": { "size": 18 },
            });
            return (vec![note, question], 1, 1);
        }
    }

    let mut style = Map::new();
    style.insert("size".into(), json!(size));
    if let Some(c) = color {
        style.insert("color".into(), json!(c));
    }
    if let Some(a) = align {
        style.insert("align".into(), json!(a));
    }
    if !tb.is_title {
        // 正文默认关掉卡片外框：PPT 的文本框本来就是裸文字，套卡片会变形。
        style.insert("frame".into(), json!(false));
    }
    let block = json!({
        "id": block_id(),
        "type": if tb.is_title { "title" } else { "text" },
        "text": text,
        "style": Value::Object(style),
    });
    (vec![block], 1, 0)
}

fn image_block(img: &domain::pptx::ImportedImage, ref_width_emu: i64, url: &str) -> Value {
    let pct = if ref_width_emu > 0 {
        ((img.width as f64 / ref_width_emu as f64) * 100.0).round() as i64
    } else {
        80
    };
    json!({
        "id": block_id(),
        "type": "image",
        "src": url,
        "width": pct.clamp(10, 100),
    })
}

fn placeholder_block(p: &domain::pptx::ImportedPlaceholder) -> Value {
    json!({
        "id": block_id(),
        "type": "text",
        "text": p.label,
        "style": { "size": 13, "color": "#94a3b8", "frame": false },
    })
}

/// 一个版面元素转出来的块 + 坐标，供分栏聚类用。
struct Piece {
    top: i64,
    bottom: i64,
    left: i64,
    right: i64,
    width: i64,
    groupable: bool,
    blocks: Vec<Value>,
    /// 图片元素：进分栏时按列宽重建（width=100%）
    image_url: Option<String>,
}

/// 判断能否并入当前分栏组：垂直带重叠 ≥50%、水平基本不重叠、总宽不超画面。
fn can_join(group: &[Piece], p: &Piece, deck_width: i64) -> bool {
    if group.is_empty() || group.len() >= 3 || deck_width <= 0 {
        return false;
    }
    let band_top = group.iter().map(|g| g.top).min().unwrap_or(0);
    let band_bottom = group.iter().map(|g| g.bottom).max().unwrap_or(0);
    let band_h = band_bottom - band_top;
    let p_h = p.bottom - p.top;
    if band_h <= 0 || p_h <= 0 {
        return false;
    }
    let overlap_y = band_bottom.min(p.bottom) - band_top.max(p.top);
    if overlap_y * 2 < band_h.min(p_h) {
        return false;
    }
    for g in group {
        let overlap_x = g.right.min(p.right) - g.left.max(p.left);
        let tol = (g.width.min(p.width) as f64 * 0.08) as i64;
        if overlap_x > tol {
            return false;
        }
    }
    let total: i64 = group.iter().map(|g| g.width).sum::<i64>() + p.width;
    (total as f64) <= deck_width as f64 * 0.95
}

fn flush_group(
    group: &mut Vec<Piece>,
    out: &mut Vec<Value>,
    deck: &ImportedDeck,
    summary: &mut ImportSummary,
) {
    if group.len() >= 2 {
        let cols: Vec<Value> = group
            .iter()
            .map(|g| {
                if let Some(url) = &g.image_url {
                    // 列内图片撑满本列
                    Value::Array(vec![json!({
                        "id": block_id(),
                        "type": "image",
                        "src": url,
                        "width": 100,
                    })])
                } else {
                    Value::Array(g.blocks.clone())
                }
            })
            .collect();
        let widths: Vec<Value> = group
            .iter()
            .map(|g| {
                let pct = if deck.width_emu > 0 {
                    ((g.width as f64 / deck.width_emu as f64) * 100.0).round() as i64
                } else {
                    50
                };
                json!(pct.clamp(10, 90))
            })
            .collect();
        out.push(json!({
            "id": block_id(),
            "type": "columns",
            "cols": cols,
            "widths": widths,
        }));
        summary.columns += 1;
    } else if let Some(g) = group.first() {
        out.extend(g.blocks.iter().cloned());
    }
    group.clear();
}

fn page_blocks(
    slide: &ImportedSlide,
    deck: &ImportedDeck,
    si: usize,
    urls: &HashMap<(usize, usize), String>,
    page_title: &str,
    summary: &mut ImportSummary,
) -> Vec<Value> {
    // 先把每个版面元素转成块，记下坐标；再聚类还原左右分栏。
    let mut pieces: Vec<Piece> = Vec::new();
    for (ii, item) in slide.items.iter().enumerate() {
        if pieces.len() >= domain::pptx::MAX_ITEMS_PER_SLIDE {
            break;
        }
        match item {
            ImportedItem::Text(tb) => {
                let (bs, texts, questions) = text_block(tb, page_title, slide.notes.as_deref());
                summary.texts += texts;
                summary.questions += questions;
                if bs.is_empty() {
                    continue;
                }
                pieces.push(Piece {
                    top: tb.top,
                    bottom: tb.top + tb.height,
                    left: tb.left,
                    right: tb.left + tb.width,
                    width: tb.width,
                    groupable: !tb.is_title && questions == 0 && tb.width > 0 && tb.height > 0,
                    blocks: bs,
                    image_url: None,
                });
            }
            ImportedItem::Image(img) => match urls.get(&(si, ii)) {
                Some(url) => {
                    let block = image_block(img, deck.width_emu, url);
                    summary.images += 1;
                    pieces.push(Piece {
                        top: img.top,
                        bottom: img.top + img.height,
                        left: img.left,
                        right: img.left + img.width,
                        width: img.width,
                        groupable: img.width > 0 && img.height > 0,
                        blocks: vec![block],
                        image_url: Some(url.clone()),
                    });
                }
                None => {
                    pieces.push(Piece {
                        top: img.top,
                        bottom: img.top,
                        left: img.left,
                        right: img.left,
                        width: 0,
                        groupable: false,
                        blocks: vec![placeholder_block(&domain::pptx::ImportedPlaceholder {
                            left: img.left,
                            top: img.top,
                            label: "图片未能导入".to_string(),
                        })],
                        image_url: None,
                    });
                    summary.skipped += 1;
                }
            },
            ImportedItem::Placeholder(p) => {
                pieces.push(Piece {
                    top: p.top,
                    bottom: p.top,
                    left: p.left,
                    right: p.left,
                    width: 0,
                    groupable: false,
                    blocks: vec![placeholder_block(p)],
                    image_url: None,
                });
                summary.skipped += 1;
            }
        }
    }

    let mut blocks = Vec::new();
    let mut group: Vec<Piece> = Vec::new();
    for piece in pieces {
        if piece.groupable && can_join(&group, &piece, deck.width_emu) {
            group.push(piece);
            continue;
        }
        flush_group(&mut group, &mut blocks, deck, summary);
        if piece.groupable {
            group.push(piece);
        } else {
            blocks.extend(piece.blocks);
        }
    }
    flush_group(&mut group, &mut blocks, deck, summary);

    if let Some(notes) = &slide.notes {
        let notes = notes.trim();
        if !notes.is_empty() {
            blocks.push(json!({
                "id": block_id(),
                "type": "note",
                "text": notes.chars().take(4000).collect::<String>(),
                "teacherOnly": true,
                "style": { "size": 14 },
            }));
            summary.notes += 1;
        }
    }
    blocks
}

/// 纯函数：中间模型 + 图片 URL → 课件文档。单测直接喂构造好的模型。
pub fn build_doc(
    deck: &ImportedDeck,
    title: &str,
    urls: &HashMap<(usize, usize), String>,
) -> (Value, ImportSummary) {
    build_doc_range(deck, 0..deck.slides.len(), title, urls)
}

/// 只组装指定页区间（按节拆分时每个区间一份课件）；
/// 图片 URL 的键仍是「全文件页下标」，所以这里带全局偏移。
pub fn build_doc_range(
    deck: &ImportedDeck,
    range: std::ops::Range<usize>,
    title: &str,
    urls: &HashMap<(usize, usize), String>,
) -> (Value, ImportSummary) {
    let mut summary = ImportSummary::default();
    let slides = &deck.slides[range.clone()];
    let bg = slides
        .iter()
        .find_map(|s| s.background.clone())
        .filter(|c| !c.eq_ignore_ascii_case("#FFFFFF"))
        .unwrap_or_else(|| "#ffffff".to_string());
    let pages: Vec<Value> = slides
        .iter()
        .enumerate()
        .map(|(i, slide)| {
            let si = range.start + i;
            let page_title = slide
                .title
                .as_deref()
                .map(|t| t.trim())
                .filter(|t| !t.is_empty())
                .map(|t| t.chars().take(60).collect::<String>())
                .unwrap_or_else(|| format!("第 {} 页", si + 1));
            let blocks = page_blocks(slide, deck, si, urls, &page_title, &mut summary);
            summary.pages += 1;
            json!({
                "id": page_id(),
                "title": page_title,
                "blocks": blocks,
            })
        })
        .collect();

    let doc = json!({
        "v": 2,
        "theme": {
            "font": DEFAULT_THEME_FONT,
            "size": if deck.is_wide() { 20 } else { 22 },
            "color": "#1f2937",
            "bg": bg,
            "accent": "#0f5132",
            "pagerStyle": "bar",
            "pagerPrev": "上一页",
            "pagerNext": "下一页",
        },
        "title": title,
        "pages": pages,
    });
    (doc, summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use domain::pptx::{ImportedItem, ImportedParagraph, ImportedRun};

    fn para(text: &str) -> ImportedParagraph {
        ImportedParagraph {
            runs: vec![ImportedRun {
                text: text.to_string(),
                size_pt: Some(18.0),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn text_box(lines: &[&str]) -> ImportedTextBox {
        ImportedTextBox {
            paragraphs: lines.iter().map(|l| para(l)).collect(),
            ..Default::default()
        }
    }

    fn question_box() -> ImportedTextBox {
        text_box(&[
            "某网络 192.168.1.0/24 划分为 4 个子网，掩码是？",
            "A. 255.255.255.0",
            "B. 255.255.255.192",
            "C. 255.255.255.224",
            "D. 255.255.255.240",
        ])
    }

    fn deck_with(slides: Vec<ImportedSlide>) -> ImportedDeck {
        ImportedDeck {
            width_emu: 12192000,
            height_emu: 6858000,
            slides,
        }
    }

    #[test]
    fn detects_four_choice_question_keeps_note() {
        let tb = question_box();
        let (blocks, texts, questions) = text_block(&tb, "例题", None);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["type"], "note");
        assert_eq!(blocks[1]["type"], "single");
        assert_eq!(blocks[1]["options"].as_array().unwrap().len(), 4);
        assert_eq!(blocks[1]["answer"], 0);
        assert_eq!(texts, 1);
        assert_eq!(questions, 1);
    }

    #[test]
    fn bold_option_line_still_detected_as_choice() {
        // 选项带 ** 标记时也要能识别（旧实现会被富文本标记干扰）
        let mut tb = question_box();
        tb.paragraphs[2].runs[0].bold = true;
        let (blocks, _, questions) = text_block(&tb, "例题", None);
        assert_eq!(questions, 1);
        assert_eq!(blocks[1]["type"], "single");
        // 唯一加粗 → 答案 B
        assert_eq!(blocks[1]["answer"], 1);
    }

    #[test]
    fn answer_from_notes_wins() {
        let tb = question_box();
        let (blocks, _, _) = text_block(&tb, "例题", Some("讲评：答案：C，借 2 位。"));
        assert_eq!(blocks[1]["answer"], 2);
        assert!(blocks[0]["text"].as_str().unwrap().contains("备注"));
    }

    #[test]
    fn answer_from_checkmark() {
        let mut tb = question_box();
        tb.paragraphs[4].runs[0].text = "D. 255.255.255.240 ✔".to_string();
        let (blocks, _, _) = text_block(&tb, "例题", None);
        assert_eq!(blocks[1]["answer"], 3);
    }

    #[test]
    fn answer_from_unique_color() {
        let mut tb = question_box();
        tb.paragraphs[2].runs[0].color = Some("#00B050".to_string());
        let (blocks, _, _) = text_block(&tb, "例题", None);
        assert_eq!(blocks[1]["answer"], 1);
        assert!(blocks[0]["text"].as_str().unwrap().contains("颜色"));
    }

    #[test]
    fn all_different_colors_do_not_guess() {
        let mut tb = question_box();
        for (i, c) in ["#111111", "#222222", "#333333", "#444444"]
            .iter()
            .enumerate()
        {
            tb.paragraphs[i + 1].runs[0].color = Some(c.to_string());
        }
        let (blocks, _, _) = text_block(&tb, "例题", None);
        assert_eq!(blocks[1]["answer"], 0);
    }

    #[test]
    fn plain_bullets_stay_text() {
        let tb = text_box(&["IP 地址与子网掩码", "路由选择", "交换与转发"]);
        let (blocks, texts, questions) = text_block(&tb, "本节要点", None);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[0]["style"]["frame"], false);
        assert_eq!(texts, 1);
        assert_eq!(questions, 0);
    }

    #[test]
    fn two_options_are_not_a_question() {
        let tb = text_box(&["判断题：/24 有 254 个可用地址", "A. 对", "B. 错"]);
        let (blocks, _, questions) = text_block(&tb, "判断", None);
        assert_eq!(questions, 0);
        assert_eq!(blocks[0]["type"], "text");
    }

    #[test]
    fn image_width_is_percent_of_reference() {
        let img = domain::pptx::ImportedImage {
            width: 6096000,
            ..Default::default()
        };
        let block = image_block(&img, 12192000, "/api/files/x/raw");
        assert_eq!(block["width"], 50);
        assert_eq!(block["src"], "/api/files/x/raw");
    }

    #[test]
    fn side_by_side_boxes_become_columns() {
        let mut left = text_box(&["左栏要点一", "左栏要点二"]);
        left.left = 457200;
        left.top = 1828800;
        left.width = 5000000;
        left.height = 3000000;
        let mut right = text_box(&["右栏说明一", "右栏说明二"]);
        right.left = 6500000;
        right.top = 1900000;
        right.width = 5000000;
        right.height = 3000000;
        let slide = ImportedSlide {
            title: Some("双栏页".into()),
            items: vec![ImportedItem::Text(left), ImportedItem::Text(right)],
            ..Default::default()
        };
        let (doc, summary) = build_doc(&deck_with(vec![slide]), "t", &HashMap::new());
        assert_eq!(summary.columns, 1);
        let blocks = doc["pages"][0]["blocks"].as_array().unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0]["type"], "columns");
        assert_eq!(blocks[0]["cols"].as_array().unwrap().len(), 2);
        parse_deck_json(&doc.to_string()).expect("columns 结构必须能被 DeckDoc 解析");
    }

    #[test]
    fn stacked_boxes_stay_separate() {
        let mut top = text_box(&["上段"]);
        top.left = 457200;
        top.top = 1000000;
        top.width = 11000000;
        top.height = 1500000;
        let mut bottom = text_box(&["下段"]);
        bottom.left = 457200;
        bottom.top = 3000000;
        bottom.width = 11000000;
        bottom.height = 1500000;
        let slide = ImportedSlide {
            items: vec![ImportedItem::Text(top), ImportedItem::Text(bottom)],
            ..Default::default()
        };
        let (doc, summary) = build_doc(&deck_with(vec![slide]), "t", &HashMap::new());
        assert_eq!(summary.columns, 0);
        assert_eq!(doc["pages"][0]["blocks"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn question_box_never_grouped_into_columns() {
        let mut q = question_box();
        q.left = 457200;
        q.top = 1828800;
        q.width = 5000000;
        q.height = 3000000;
        let mut right = text_box(&["右栏说明"]);
        right.left = 6500000;
        right.top = 1900000;
        right.width = 5000000;
        right.height = 3000000;
        let slide = ImportedSlide {
            items: vec![ImportedItem::Text(q), ImportedItem::Text(right)],
            ..Default::default()
        };
        let (doc, summary) = build_doc(&deck_with(vec![slide]), "t", &HashMap::new());
        assert_eq!(summary.columns, 0);
        assert_eq!(summary.questions, 1);
        parse_deck_json(&doc.to_string()).expect("题目页结构必须可解析");
    }

    #[test]
    fn section_ranges_split_at_section_starts() {
        let s = |section: Option<&str>| ImportedSlide {
            section: section.map(|x| x.to_string()),
            items: vec![ImportedItem::Text(text_box(&["正文"]))],
            ..Default::default()
        };
        let slides = vec![
            s(None),
            s(Some("第一章")),
            s(None),
            s(Some("第二章")),
            s(None),
        ];
        let ranges = section_ranges(&slides);
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0].0, None);
        assert_eq!(ranges[0].1, 0..1);
        assert_eq!(ranges[1].0, Some("第一章"));
        assert_eq!(ranges[1].1, 1..3);
        assert_eq!(ranges[2].1, 3..5);
    }

    #[test]
    fn build_doc_range_keeps_global_image_keys() {
        let img = domain::pptx::ImportedImage {
            width: 6096000,
            ext: "png".into(),
            ..Default::default()
        };
        let slides = vec![
            ImportedSlide {
                items: vec![ImportedItem::Text(text_box(&["第一页"]))],
                ..Default::default()
            },
            ImportedSlide {
                section: Some("第二节".into()),
                items: vec![ImportedItem::Image(img)],
                ..Default::default()
            },
        ];
        let deck = deck_with(slides);
        let mut urls = HashMap::new();
        urls.insert((1usize, 0usize), "/api/files/y/raw".to_string());
        let (doc, summary) = build_doc_range(&deck, 1..2, "第二节", &urls);
        assert_eq!(summary.images, 1);
        assert_eq!(doc["pages"][0]["blocks"][0]["src"], "/api/files/y/raw");
    }

    #[test]
    fn build_doc_gives_every_page_a_title_and_ids() {
        let slide = ImportedSlide {
            title: None,
            items: vec![ImportedItem::Text(text_box(&["正文"]))],
            ..Default::default()
        };
        let (doc, summary) = build_doc(&deck_with(vec![slide]), "测试课件", &HashMap::new());
        assert_eq!(summary.pages, 1);
        assert_eq!(doc["pages"][0]["title"], "第 1 页");
        assert!(doc["pages"][0]["id"].as_str().unwrap().starts_with('p'));
        assert!(doc["pages"][0]["blocks"][0]["id"]
            .as_str()
            .unwrap()
            .starts_with('b'));
        parse_deck_json(&doc.to_string()).expect("doc 必须能被 DeckDoc 解析");
    }

    #[test]
    fn notes_become_teacher_only_blocks() {
        let slide = ImportedSlide {
            title: Some("带备注".into()),
            notes: Some("先回顾 /24".into()),
            items: vec![ImportedItem::Text(text_box(&["正文"]))],
            ..Default::default()
        };
        let (doc, summary) = build_doc(&deck_with(vec![slide]), "t", &HashMap::new());
        assert_eq!(summary.notes, 1);
        let blocks = doc["pages"][0]["blocks"].as_array().unwrap();
        assert_eq!(blocks.last().unwrap()["type"], "note");
        assert_eq!(blocks.last().unwrap()["teacherOnly"], true);
    }

    #[test]
    fn file_name_becomes_title() {
        assert_eq!(lesson_title_from("第2章 子网划分.pptx"), "第2章 子网划分");
        assert_eq!(lesson_title_from("  a  b  .pptx"), "a b");
        assert_eq!(lesson_title_from(".pptx"), "导入的课件");
    }
}
