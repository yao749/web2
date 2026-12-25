//! PPTX 结构化导入的中间模型。
//!
//! 这里只表达「从演示文稿里读出来的东西」——文本、图片、占位提示，
//! 以及版面坐标（EMU）。zip/XML/Python 等实现细节属于基础设施适配器。
//! 把 PPT 变成课件块是应用层的事（见 `application::deck_import`）。

/// 一次导入最多接收的页数，防止超大文件把服务打满。
pub const MAX_SLIDES: usize = 200;
/// 单页最多接收的版面元素。
pub const MAX_ITEMS_PER_SLIDE: usize = 400;
/// 单个文本框最多保留的字符数。
pub const MAX_TEXT_CHARS: usize = 20_000;
/// 一次导入最多接收的图片数量。
pub const MAX_IMAGES: usize = 400;
/// 单张图片的字节上限（超出则降级成占位提示）。
pub const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;

/// 演示文稿整体：页面尺寸用来把图片宽度换算成百分比。
#[derive(Debug, Clone, Default)]
pub struct ImportedDeck {
    pub width_emu: i64,
    pub height_emu: i64,
    pub slides: Vec<ImportedSlide>,
}

impl ImportedDeck {
    /// 宽高比是否为 16:9（判断页边距是否按宽屏版式处理）。
    pub fn is_wide(&self) -> bool {
        if self.width_emu <= 0 || self.height_emu <= 0 {
            return true;
        }
        let ratio = self.width_emu as f64 / self.height_emu as f64;
        (1.6..1.85).contains(&ratio)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ImportedSlide {
    /// 标题占位符的文字（用作页名，缺省时上层生成「第 N 页」）
    pub title: Option<String>,
    /// 页面纯色背景（#RRGGBB），拿不到就沿用课件主题
    pub background: Option<String>,
    /// 演讲者备注，导入后变成「教师专属」块
    pub notes: Option<String>,
    /// 本页是一个新「节」的起点（PPT 原生节或节标题版式），用于按节拆分课件
    pub section: Option<String>,
    /// 已按版面从上到下、从左到右排过序
    pub items: Vec<ImportedItem>,
}

#[derive(Debug, Clone)]
pub enum ImportedItem {
    Text(ImportedTextBox),
    Image(ImportedImage),
    /// 图表 / SmartArt / 不支持的图片格式：保留位置提示，不强行渲染
    Placeholder(ImportedPlaceholder),
}

#[derive(Debug, Clone, Default)]
pub struct ImportedTextBox {
    pub left: i64,
    pub top: i64,
    pub width: i64,
    pub height: i64,
    /// 标题占位符（渲染成 `title` 块，字号更大、不带卡片外框）
    pub is_title: bool,
    pub paragraphs: Vec<ImportedParagraph>,
}

impl ImportedTextBox {
    /// 纯文本（用于页名、题干识别）；多段落用换行分隔。
    pub fn plain_text(&self) -> String {
        let mut lines = Vec::new();
        for p in &self.paragraphs {
            let t = p.plain_text();
            if !t.trim().is_empty() {
                lines.push(t);
            }
        }
        lines.join("\n")
    }

    /// 出现最多的字号（磅）。PPT 里正文常混排小号脚注，取众数比取最大值稳。
    pub fn dominant_size_pt(&self) -> Option<f32> {
        let mut pairs: Vec<(u32, usize)> = Vec::new();
        for p in &self.paragraphs {
            for r in &p.runs {
                if let Some(pt) = r.size_pt {
                    let key = (pt * 10.0).round().max(1.0) as u32;
                    match pairs.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, n)) => *n += r.text.chars().count().max(1),
                        None => pairs.push((key, r.text.chars().count().max(1))),
                    }
                }
            }
        }
        pairs
            .into_iter()
            .max_by_key(|(_, n)| *n)
            .map(|(k, _)| k as f32 / 10.0)
    }

    /// 主色（出现最多的非空颜色）。
    pub fn dominant_color(&self) -> Option<String> {
        let mut pairs: Vec<(String, usize)> = Vec::new();
        for p in &self.paragraphs {
            for r in &p.runs {
                if let Some(c) = &r.color {
                    let c = c.to_uppercase();
                    match pairs.iter_mut().find(|(k, _)| *k == c) {
                        Some((_, n)) => *n += r.text.chars().count().max(1),
                        None => pairs.push((c, r.text.chars().count().max(1))),
                    }
                }
            }
        }
        pairs.into_iter().max_by_key(|(_, n)| *n).map(|(c, _)| c)
    }

    /// 段落对齐（取第一个显式对齐，缺省交给渲染器）。
    pub fn dominant_align(&self) -> Option<String> {
        self.paragraphs
            .iter()
            .find_map(|p| p.align.as_deref())
            .map(|a| match a {
                "center" => "center",
                "right" => "right",
                "justify" => "justify",
                _ => "left",
            })
            .map(|s| s.to_string())
    }
}

#[derive(Debug, Clone, Default)]
pub struct ImportedParagraph {
    pub level: u8,
    pub align: Option<String>,
    pub runs: Vec<ImportedRun>,
}

impl ImportedParagraph {
    pub fn plain_text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ImportedRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub size_pt: Option<f32>,
    /// #RRGGBB；主题色/继承色为 None
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ImportedImage {
    pub left: i64,
    pub top: i64,
    pub width: i64,
    pub height: i64,
    /// 扩展名（png/jpg/gif/webp）
    pub ext: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct ImportedPlaceholder {
    pub left: i64,
    pub top: i64,
    pub label: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, size: f32) -> ImportedRun {
        ImportedRun {
            text: text.to_string(),
            size_pt: Some(size),
            ..Default::default()
        }
    }

    #[test]
    fn dominant_size_prefers_more_text_not_larger_font() {
        let tb = ImportedTextBox {
            paragraphs: vec![
                ImportedParagraph {
                    runs: vec![run("大标题", 32.0)],
                    ..Default::default()
                },
                ImportedParagraph {
                    runs: vec![run("这一句正文比较长，占的字数更多", 18.0)],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(tb.dominant_size_pt(), Some(18.0));
    }

    #[test]
    fn plain_text_skips_blank_paragraphs() {
        let tb = ImportedTextBox {
            paragraphs: vec![
                ImportedParagraph {
                    runs: vec![run("第一行", 18.0)],
                    ..Default::default()
                },
                ImportedParagraph::default(),
                ImportedParagraph {
                    runs: vec![run("第三行", 18.0)],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(tb.plain_text(), "第一行\n第三行");
    }
}
