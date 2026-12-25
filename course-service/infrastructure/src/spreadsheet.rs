//! Excel（xlsx）名册解析适配器：实现 domain 的 SheetParser 端口。
//! calamine / 表头识别 / 单元格类型这些文件格式细节只允许出现在这里。

use calamine::{open_workbook_auto_from_rs, Data, Reader, Sheets, Xlsx};
use domain::error::{DomainError, DomainResult};
use domain::ports::{SheetParser, TimetableParser};
use domain::schedule::{parse_time_range, ScheduleEntry};
use domain::student::{StudentRow, MAX_IMPORT_ROWS};
use domain::user::{Password, TeacherSeed, UserId};

#[derive(Default)]
pub struct CalamineSheetParser;

/// 单份名册文件大小上限（5000 行的 xlsx 通常远小于 1MB）
const MAX_SHEET_BYTES: usize = 10 * 1024 * 1024;
/// xlsx 解压后总大小上限，防“几 KB 压缩包解压成几百 MB”的内存炸弹。
const MAX_SHEET_UNCOMPRESSED: u64 = 64 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 4096;

fn cell_text(c: &Data) -> String {
    match c {
        Data::String(s) => s.trim().to_string(),
        Data::Float(f) => {
            if f.fract() == 0.0 {
                format!("{}", *f as i64)
            } else if *f > 0.0 && *f < 1.0 {
                // Excel 的“时间”列常以 0.3333 这样的日期小数存；转成 HH:MM
                let mins = (*f * 24.0 * 60.0).round() as u32;
                if mins < 24 * 60 {
                    format!("{:02}:{:02}", mins / 60, mins % 60)
                } else {
                    f.to_string()
                }
            } else {
                f.to_string()
            }
        }
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => b.to_string(),
        Data::DateTimeIso(s) => s.clone(),
        Data::DurationIso(s) => s.clone(),
        _ => String::new(),
    }
}

/// 打开第一张工作表，返回 (表头, 数据行)。
fn open_sheet(file_name: &str, bytes: &[u8]) -> DomainResult<(Vec<String>, Vec<Vec<String>>)> {
    if !file_name.to_ascii_lowercase().ends_with(".xlsx") {
        return Err(DomainError::invalid(
            "只支持 .xlsx 格式的 Excel 文件（xls/csv 请另存为 xlsx）",
        ));
    }
    if bytes.len() > MAX_SHEET_BYTES {
        return Err(DomainError::invalid("Excel 文件太大（上限 10MB）"));
    }
    crate::zip_guard::ensure_zip_budget(bytes, MAX_SHEET_UNCOMPRESSED, MAX_ZIP_ENTRIES)?;
    let mut wb: Xlsx<_> = Xlsx::new(std::io::Cursor::new(bytes))
        .map_err(|_| DomainError::invalid("打不开这个文件：不是有效的 xlsx"))?;
    let names = wb.sheet_names().to_vec();
    let first = names
        .first()
        .ok_or_else(|| DomainError::invalid("Excel 里没有工作表"))?
        .clone();
    let range = wb
        .worksheet_range(&first)
        .map_err(|_| DomainError::invalid("读取工作表失败"))?;
    let mut rows = range.rows();
    let header = rows
        .next()
        .ok_or_else(|| DomainError::invalid("Excel 是空的：第一行需要表头"))?
        .iter()
        .map(cell_text)
        .collect();
    let data = rows.map(|r| r.iter().map(cell_text).collect()).collect();
    Ok((header, data))
}

impl SheetParser for CalamineSheetParser {
    fn parse_students(&self, file_name: &str, bytes: &[u8]) -> DomainResult<Vec<StudentRow>> {
        let (header, data) = open_sheet(file_name, bytes)?;
        let mut col_no = None;
        let mut col_name = None;
        let mut col_year = None;
        let mut col_class = None;
        let mut col_school = None;
        for (i, t) in header.iter().enumerate() {
            if t.contains("学号") {
                col_no = Some(i);
            } else if t.contains("姓名") || t == "名字" {
                col_name = Some(i);
            } else if t.contains("入学年份") || t.contains("年级") || t.contains("入学") {
                col_year = Some(i);
            } else if t.contains("班级") || t.contains("班") {
                col_class = Some(i);
            } else if t.contains("学校") || t.contains("单位") {
                col_school = Some(i);
            }
        }
        let (col_no, col_year, col_class) = match (col_no, col_year, col_class) {
            (Some(a), Some(b), Some(c)) => (a, b, c),
            _ => {
                return Err(DomainError::invalid(
                    "表头缺列：需要「学号」「入学年份」「班级」（姓名可选），可下载模板对照",
                ))
            }
        };
        let mut out = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        for (idx, r) in data.iter().enumerate() {
            let get = |i: usize| r.get(i).cloned().unwrap_or_default();
            let no = get(col_no);
            let year_raw = get(col_year);
            let class = get(col_class);
            if no.is_empty() && year_raw.is_empty() && class.is_empty() {
                continue; // Excel 常带空尾行
            }
            let row_no = idx + 2; // 表头占第 1 行
            let row = StudentRow {
                student_no: no,
                student_name: col_name.map(get).unwrap_or_default(),
                enrollment_year: year_raw.parse().unwrap_or(0),
                class_name: class,
                school: col_school.map(get).unwrap_or_default(),
            };
            match row.normalize(row_no) {
                Ok(v) => out.push(v),
                Err(e) => {
                    if errors.len() < 8 {
                        errors.push(e.to_string());
                    }
                }
            }
            if out.len() > MAX_IMPORT_ROWS {
                return Err(DomainError::invalid(format!(
                    "行数超过上限 {MAX_IMPORT_ROWS}，请拆分文件"
                )));
            }
        }
        if !errors.is_empty() {
            return Err(DomainError::invalid(format!(
                "Excel 有 {} 处问题：{}",
                errors.len(),
                errors.join("；")
            )));
        }
        if out.is_empty() {
            return Err(DomainError::invalid("Excel 里没有学生数据行"));
        }
        // 文件内部同键去重（后行覆盖前行的姓名）
        let mut dedup: std::collections::HashMap<(String, i32, String), StudentRow> =
            std::collections::HashMap::new();
        for r in out {
            dedup.insert(
                (
                    r.student_no.clone(),
                    r.enrollment_year,
                    r.class_name.clone(),
                ),
                r,
            );
        }
        Ok(dedup.into_values().collect())
    }

    fn parse_teachers(&self, file_name: &str, bytes: &[u8]) -> DomainResult<Vec<TeacherSeed>> {
        let (header, data) = open_sheet(file_name, bytes)?;
        let mut c_id = None;
        let mut c_name = None;
        let mut c_school = None;
        let mut c_pwd = None;
        let mut c_role = None;
        let mut c_expires = None;
        for (i, t) in header.iter().enumerate() {
            if t.contains("工号") || t.contains("账号") || t.contains("用户名") {
                c_id = Some(i);
            } else if t.contains("姓名") || t == "名字" {
                c_name = Some(i);
            } else if t.contains("学校") || t.contains("单位") {
                c_school = Some(i);
            } else if t.contains("密码") {
                c_pwd = Some(i);
            } else if t.contains("角色") || t == "身份" {
                c_role = Some(i);
            } else if t.contains("使用期限") || t.contains("有效期") || t.contains("到期")
            {
                c_expires = Some(i);
            }
        }
        let c_id = c_id.ok_or_else(|| DomainError::invalid("表头缺「工号」列，可下载模板对照"))?;
        let mut out = Vec::new();
        let mut errors = Vec::new();
        for (idx, r) in data.iter().enumerate() {
            let get = |i: Option<usize>| i.and_then(|j| r.get(j)).cloned().unwrap_or_default();
            let id = get(Some(c_id));
            if id.is_empty() {
                continue;
            }
            let row_no = idx + 2;
            if let Err(e) = UserId::new(&id) {
                errors.push(format!("第 {row_no} 行：工号「{id}」不合法（{e}）"));
                continue;
            }
            let pwd = get(c_pwd);
            if !pwd.is_empty() {
                if let Err(e) = Password::new(&pwd) {
                    errors.push(format!("第 {row_no} 行：{e}"));
                    continue;
                }
            }
            let seed = TeacherSeed {
                user_id: id,
                real_name: get(c_name),
                school: get(c_school),
                password: pwd,
                role: get(c_role),
                access_expires_at: get(c_expires),
            };
            if let Err(e) = seed.imported_role() {
                errors.push(format!("第 {row_no} 行：{e}"));
                continue;
            }
            if seed.imported_role()? == domain::user::Role::Intern
                && seed.access_expires_at.trim().is_empty()
            {
                errors.push(format!("第 {row_no} 行：实习生必须填写使用期限"));
                continue;
            }
            out.push(seed);
            if out.len() > 2000 {
                return Err(DomainError::invalid("一次最多导入 2000 名教师"));
            }
        }
        if !errors.is_empty() {
            return Err(DomainError::invalid(errors.join("；")));
        }
        if out.is_empty() {
            return Err(DomainError::invalid("Excel 里没有教师数据行"));
        }
        Ok(out)
    }

    fn parse_grades(
        &self,
        file_name: &str,
        bytes: &[u8],
    ) -> DomainResult<Vec<domain::grade::GradeSheetRow>> {
        let (header, data) = open_sheet(file_name, bytes)?;
        let mut c_no = None;
        let mut c_name = None;
        let mut c_class = None;
        let mut c_exam = None;
        let mut c_subject = None;
        let mut c_date = None;
        let mut c_full = None;
        let mut c_score = None;
        for (i, t) in header.iter().enumerate() {
            let h = t.trim();
            if h.contains("学号") || h.contains("考号") || h.contains("学籍号") {
                c_no = Some(i);
            } else if h.contains("姓名") || h == "名字" {
                c_name = Some(i);
            } else if h.contains("班级") || h == "班" {
                c_class = Some(i);
            } else if h.contains("考试名称") || h.contains("考试名") || h == "考试" {
                c_exam = Some(i);
            } else if h.contains("科目") || h.contains("学科") {
                c_subject = Some(i);
            } else if h.contains("日期") || h.contains("时间") {
                c_date = Some(i);
            } else if h.contains("满分") || h.contains("总分") || h == "满分" {
                c_full = Some(i);
            } else if h.contains("得分率") {
                // “得分率”不是分数列，跳过
            } else if h.contains("分数") || h == "成绩" || h == "得分" || h.contains("成绩分")
            {
                c_score = Some(i);
            }
        }
        let c_no = c_no.ok_or_else(|| {
            DomainError::invalid(
                "表头缺「学号」列（模板列：学号、姓名、分数、满分…），可下载模板对照",
            )
        })?;
        let c_score = c_score.ok_or_else(|| {
            DomainError::invalid(
                "表头缺「分数」列（模板列：学号、姓名、分数、满分…），可下载模板对照",
            )
        })?;
        let mut out = Vec::new();
        for (idx, r) in data.iter().enumerate() {
            let get = |i: Option<usize>| i.and_then(|j| r.get(j)).cloned().unwrap_or_default();
            let no = get(Some(c_no));
            let score = r.get(c_score).cloned().unwrap_or_default();
            if no.trim().is_empty() && score.trim().is_empty() && get(c_name).trim().is_empty() {
                continue; // 空尾行
            }
            out.push(domain::grade::GradeSheetRow {
                row_no: idx + 2,
                student_no: no,
                student_name: get(c_name),
                class_name: get(c_class),
                exam_name: get(c_exam),
                subject: get(c_subject),
                exam_date: get(c_date),
                full_score: get(c_full),
                score,
            });
            if out.len() > 5000 {
                return Err(DomainError::invalid("一次最多导入 5000 行成绩"));
            }
        }
        if out.is_empty() {
            return Err(DomainError::invalid("Excel 里没有成绩数据行"));
        }
        Ok(out)
    }
}

// ======================= 教师课表解析 =======================

const MAX_TIMETABLE_BYTES: usize = 20 * 1024 * 1024;

fn weekday_of(raw: &str) -> Option<i32> {
    let s = raw.trim().replace([' ', '\n', '\r'], "");
    if s.is_empty() {
        return None;
    }
    let tail = s
        .trim_start_matches("星期")
        .trim_start_matches("周")
        .trim_start_matches("礼拜");
    let day = match tail {
        "一" | "1" | "01" => 1,
        "二" | "2" | "02" => 2,
        "三" | "3" | "03" => 3,
        "四" | "4" | "04" => 4,
        "五" | "5" | "05" => 5,
        "六" | "6" | "06" => 6,
        "日" | "天" | "七" | "7" | "07" => 7,
        _ => {
            let t = s.as_str();
            if t.contains("星期一") || t.contains("周一") {
                1
            } else if t.contains("星期二") || t.contains("周二") {
                2
            } else if t.contains("星期三") || t.contains("周三") {
                3
            } else if t.contains("星期四") || t.contains("周四") {
                4
            } else if t.contains("星期五") || t.contains("周五") {
                5
            } else if t.contains("星期六") || t.contains("周六") {
                6
            } else if t.contains("星期日")
                || t.contains("星期天")
                || t.contains("周日")
                || t.contains("周天")
            {
                7
            } else {
                return None;
            }
        }
    };
    Some(day)
}

fn header_col(header: &[String], keys: &[&str]) -> Option<usize> {
    header.iter().position(|t| {
        let s = t.trim();
        keys.iter().any(|k| s.contains(k))
    })
}

fn looks_like_location(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || t.chars().count() > 40 {
        return false;
    }
    t.starts_with("地点")
        || t.starts_with("教室")
        || t.starts_with("场地")
        || t.contains("楼")
        || t.contains("室")
        || t.contains("馆")
        || t.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_()（）".contains(c))
}

fn split_cell(raw: &str) -> (String, String, String) {
    let normalized = raw.replace('\r', "\n");
    let lines: Vec<&str> = normalized
        .split('\n')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if lines.is_empty() {
        return (String::new(), String::new(), String::new());
    }
    let title = lines[0].to_string();
    let rest: Vec<&str> = lines[1..].to_vec();
    if rest.is_empty() {
        return (title, String::new(), String::new());
    }
    let joined = rest.join(" / ");
    if looks_like_location(&joined) {
        (title, joined, String::new())
    } else {
        (title, String::new(), joined)
    }
}

/// 周视图：星期一…星期日作为列，左侧是节次/时间。
fn parse_week_grid(rows: &[Vec<String>]) -> Option<Vec<ScheduleEntry>> {
    let mut header_idx = None;
    let mut day_cols: Vec<(usize, i32)> = Vec::new();
    for (ri, row) in rows.iter().enumerate().take(40) {
        let cols: Vec<(usize, i32)> = row
            .iter()
            .enumerate()
            .filter_map(|(ci, cell)| weekday_of(cell).map(|d| (ci, d)))
            .collect();
        if cols.len() >= 2 {
            header_idx = Some(ri);
            day_cols = cols;
            break;
        }
    }
    let header_idx = header_idx?;
    let first_day_col = day_cols.iter().map(|(c, _)| *c).min()?;
    let mut out = Vec::new();
    let mut last_time = (String::new(), String::new());
    for row in rows.iter().skip(header_idx + 1) {
        if row.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        let mut time = (String::new(), String::new());
        let mut period = String::new();
        for cell in row.iter().take(first_day_col) {
            let t = cell.trim();
            if t.is_empty() {
                continue;
            }
            if period.is_empty()
                && (t.contains('节') || t.starts_with('第') || t.contains("午"))
                && t.chars().count() <= 18
            {
                period = t.to_string();
            }
            if time.0.is_empty() {
                let parsed = parse_time_range(t);
                if !parsed.0.is_empty() {
                    time = parsed;
                }
            }
        }
        if time.0.is_empty() {
            // 合并单元格时时间可能只写在第一行：沿用上一行的时间
            time = last_time.clone();
        } else {
            last_time = time.clone();
        }
        for (ci, day) in &day_cols {
            let cell = row.get(*ci).map(String::as_str).unwrap_or("").trim();
            if cell.is_empty() {
                continue;
            }
            let (title, location, note) = split_cell(cell);
            if title.is_empty() {
                continue;
            }
            out.push(ScheduleEntry {
                weekday: *day,
                start_time: time.0.clone(),
                end_time: time.1.clone(),
                period: period.clone(),
                title,
                location,
                class_name: String::new(),
                note,
                color: String::new(),
            });
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// 清单视图：列「星期 / 课程 / 开始时间 / 结束时间 / 地点」。
fn parse_flat_list(rows: &[Vec<String>]) -> Option<Vec<ScheduleEntry>> {
    let mut header_idx = None;
    let mut c_day = None;
    let mut c_course = None;
    let mut c_start = None;
    let mut c_end = None;
    let mut c_time = None;
    let mut c_loc = None;
    let mut c_class = None;
    let mut c_period = None;
    for (ri, row) in rows.iter().enumerate().take(40) {
        let day = row.iter().position(|t| {
            t.contains("星期") || t == "周" || t.starts_with("周") && t.chars().count() <= 4
        });
        let course = header_col(row, &["课程", "科目", "内容", "名称"]);
        if day.is_some() && course.is_some() {
            header_idx = Some(ri);
            c_day = day;
            c_course = course;
            c_start = header_col(row, &["开始", "上课", "起始"]);
            c_end = header_col(row, &["结束", "下课"]);
            c_time = header_col(row, &["时间"]);
            c_loc = header_col(row, &["地点", "教室", "场地"]);
            c_class = header_col(row, &["班级", "教学班"]);
            c_period = header_col(row, &["节次", "节"]);
            break;
        }
    }
    let header_idx = header_idx?;
    let c_day = c_day?;
    let c_course = c_course?;
    let mut out = Vec::new();
    for row in rows.iter().skip(header_idx + 1) {
        let get = |i: Option<usize>| {
            i.and_then(|j| row.get(j))
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let day = weekday_of(&get(Some(c_day)));
        let Some(day) = day else {
            continue;
        };
        let title = get(Some(c_course));
        if title.is_empty() {
            continue;
        }
        let start = get(c_start);
        let end = get(c_end);
        let (mut start_time, mut end_time) = parse_time_range(&start);
        if start_time.is_empty() {
            let parsed = parse_time_range(&get(c_time));
            start_time = parsed.0;
            end_time = parsed.1;
        } else if end_time.is_empty() {
            end_time = parse_time_range(&end).0;
        }
        out.push(ScheduleEntry {
            weekday: day,
            start_time,
            end_time,
            title,
            location: get(c_loc),
            class_name: get(c_class),
            note: String::new(),
            period: get(c_period),
            color: String::new(),
        });
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// 没有表头时的兜底：前一列是星期，接着是时间段，再后面是课程。
fn parse_unheadered(rows: &[Vec<String>]) -> Option<Vec<ScheduleEntry>> {
    let mut out = Vec::new();
    for row in rows.iter().take(300) {
        if row.len() < 3 {
            continue;
        }
        let day = weekday_of(&row[0]);
        let Some(day) = day else {
            continue;
        };
        let (start, end) = parse_time_range(&row[1]);
        let title = row[2].trim();
        if title.is_empty() {
            continue;
        }
        out.push(ScheduleEntry {
            weekday: day,
            start_time: start,
            end_time: end,
            title: title.to_string(),
            location: row.get(3).map(|s| s.trim().to_string()).unwrap_or_default(),
            class_name: String::new(),
            note: String::new(),
            period: String::new(),
            color: String::new(),
        });
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn parse_sheet(rows: &[Vec<String>]) -> Option<Vec<ScheduleEntry>> {
    parse_week_grid(rows)
        .or_else(|| parse_flat_list(rows))
        .or_else(|| parse_unheadered(rows))
}

impl TimetableParser for CalamineSheetParser {
    fn parse_timetable(&self, file_name: &str, bytes: &[u8]) -> DomainResult<Vec<ScheduleEntry>> {
        let ext = std::path::Path::new(file_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "xlsx" | "xls" | "xlsm") {
            return Err(DomainError::invalid(
                "课表 Excel 只支持 .xlsx / .xls / .xlsm",
            ));
        }
        if bytes.len() > MAX_TIMETABLE_BYTES {
            return Err(DomainError::invalid("课表 Excel 太大（上限 20MB）"));
        }
        let cursor = std::io::Cursor::new(bytes);
        let mut wb: Sheets<_> = open_workbook_auto_from_rs(cursor)
            .map_err(|_| DomainError::invalid("打不开这个 Excel：不是有效的表格文件"))?;
        let names = wb.sheet_names().to_vec();
        if names.is_empty() {
            return Err(DomainError::invalid("Excel 里没有工作表"));
        }
        for name in names {
            let range = match wb.worksheet_range(&name) {
                Ok(r) => r,
                Err(_) => continue,
            };
            let rows: Vec<Vec<String>> = range
                .rows()
                .map(|r| r.iter().map(cell_text).collect())
                .collect();
            if let Some(entries) = parse_sheet(&rows) {
                if !entries.is_empty() {
                    return Ok(entries);
                }
            }
        }
        Err(DomainError::invalid(
            "没有识别到课表。请用周视图（左侧节次/时间，右侧星期一到星期日）或清单表头（星期/课程/开始时间/结束时间/地点）",
        ))
    }
}

#[cfg(test)]
mod student_parser_tests {
    use super::*;

    #[test]
    fn student_template_without_school_column_remains_valid() {
        let bytes = build_xlsx(
            &["学号", "姓名", "入学年份", "班级"],
            &[&["20240101", "张三", "2024", "计算机2401"]],
        );
        let rows = CalamineSheetParser
            .parse_students("students.xlsx", &bytes)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].school, "");
    }

    #[test]
    fn student_template_with_school_column_reads_school() {
        let bytes = build_xlsx(
            &["学号", "姓名", "入学年份", "班级", "学校"],
            &[&["20240101", "张三", "2024", "计算机2401", "广东中学"]],
        );
        let rows = CalamineSheetParser
            .parse_students("students.xlsx", &bytes)
            .unwrap();
        assert_eq!(rows[0].school, "广东中学");
    }

    #[test]
    fn grade_sheet_reads_headers_and_rows() {
        let bytes = build_xlsx(
            &[
                "学号",
                "姓名",
                "分数",
                "满分",
                "考试名称",
                "科目",
                "考试日期",
                "班级",
            ],
            &[
                &[
                    "20240101",
                    "张三",
                    "90",
                    "150",
                    "期中考试",
                    "语文",
                    "2026-11-01",
                    "计算机2401",
                ],
                &["", "", "", "", "", "", "", ""],
                &["20240102", "李四", "88", "", "", "", "", ""],
            ],
        );
        let rows = CalamineSheetParser
            .parse_grades("grades.xlsx", &bytes)
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].row_no, 2);
        assert_eq!(rows[0].student_no, "20240101");
        assert_eq!(rows[0].score, "90");
        assert_eq!(rows[0].exam_name, "期中考试");
        assert_eq!(rows[0].exam_date, "2026-11-01");
        assert_eq!(rows[1].row_no, 4);
        assert_eq!(rows[1].full_score, "");
    }

    #[test]
    fn grade_sheet_default_template_columns_accepted() {
        // 模板列：学号 姓名 分数 满分（表单补考试名称/科目/日期）
        let bytes = build_xlsx(
            &["学号", "姓名", "分数", "满分"],
            &[&["S001", "张三", "95", "100"]],
        );
        let rows = CalamineSheetParser
            .parse_grades("grades.xlsx", &bytes)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].exam_name, "");
    }

    #[test]
    fn grade_sheet_without_score_column_is_rejected() {
        let bytes = build_xlsx(&["学号", "姓名"], &[&["S001", "张三"]]);
        assert!(CalamineSheetParser
            .parse_grades("grades.xlsx", &bytes)
            .is_err());
    }

    fn build_xlsx(header: &[&str], rows: &[&[&str]]) -> Vec<u8> {
        fn col_name(index: usize) -> String {
            let mut value = index + 1;
            let mut out = String::new();
            while value > 0 {
                value -= 1;
                out.insert(0, (b'A' + (value % 26) as u8) as char);
                value /= 26;
            }
            out
        }
        fn cell(reference: &str, value: &str) -> String {
            format!(r#"<c r="{reference}" t="inlineStr"><is><t>{value}</t></is></c>"#)
        }
        let mut rows_xml = String::new();
        for (row_index, values) in std::iter::once(header)
            .chain(rows.iter().copied())
            .enumerate()
        {
            let number = row_index + 1;
            rows_xml.push_str(&format!(r#"<row r="{number}">"#));
            for (column, value) in values.iter().enumerate() {
                rows_xml.push_str(&cell(&format!("{}{number}", col_name(column)), value));
            }
            rows_xml.push_str("</row>");
        }
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{}</sheetData></worksheet>"#,
            rows_xml
        );
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file::<_, ()>("[Content_Types].xml", zip::write::FileOptions::default())
            .unwrap();
        std::io::Write::write_all(
                &mut zip,
                br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
            )
            .unwrap();
        zip.start_file::<_, ()>("_rels/.rels", zip::write::FileOptions::default())
            .unwrap();
        std::io::Write::write_all(
                &mut zip,
                br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
            )
            .unwrap();
        zip.start_file::<_, ()>("xl/workbook.xml", zip::write::FileOptions::default())
            .unwrap();
        std::io::Write::write_all(
                &mut zip,
                br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            )
            .unwrap();
        zip.start_file::<_, ()>(
            "xl/_rels/workbook.xml.rels",
            zip::write::FileOptions::default(),
        )
        .unwrap();
        std::io::Write::write_all(
                &mut zip,
                br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            )
            .unwrap();
        zip.start_file::<_, ()>(
            "xl/worksheets/sheet1.xml",
            zip::write::FileOptions::default(),
        )
        .unwrap();
        std::io::Write::write_all(&mut zip, xml.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }
}
