//! Office 系ファイル（docx / pptx / Excel）。

use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
};

use calamine::{open_workbook_auto, Data, Reader};
use quick_xml::{events::Event, Reader as XmlReader};
use zip::ZipArchive;

use super::{ExtractOptions, Raw, TextBuf};

/// zip 内の 1 エントリから読む最大バイト数（zip 爆弾対策）。
const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
/// Excel で 1 シートから読む最大行数。
const MAX_SHEET_ROWS: usize = 2000;

type Archive = ZipArchive<BufReader<File>>;

fn open_archive(path: &Path) -> Result<Archive, String> {
    let file = File::open(path).map_err(|e| format!("ファイルを開けませんでした: {e}"))?;
    ZipArchive::new(BufReader::new(file))
        .map_err(|e| format!("Office ファイルとして開けませんでした（破損、またはパスワード付きの可能性があります）: {e}"))
}

fn read_entry(archive: &mut Archive, name: &str) -> Option<Vec<u8>> {
    let entry = archive.by_name(name).ok()?;
    let mut bytes = Vec::new();
    entry.take(MAX_ENTRY_BYTES).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// XML から段落ごとに本文を集める。`w:p` / `a:p` を段落、`t` を文字列の要素とみなす。
fn xml_paragraph_text(xml: &[u8], buf: &mut TextBuf) {
    let mut reader = XmlReader::from_reader(xml);
    let mut tmp = Vec::new();
    let mut in_t = false;
    let mut in_tabs = false;
    loop {
        if buf.full {
            return;
        }
        match reader.read_event_into(&mut tmp) {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "t" => in_t = true,
                "tabs" => in_tabs = true,
                _ => {}
            },
            Ok(Event::Empty(e)) => match e.local_name().as_ref() {
                "tab" if !in_tabs => buf.push_char('\t'),
                "br" | "cr" => buf.push_char('\n'),
                _ => {}
            },
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "t" => in_t = false,
                "tabs" => in_tabs = false,
                "p" => buf.push_char('\n'),
                _ => {}
            },
            Ok(Event::Text(t)) if in_t => buf.push_str(&t),
            Ok(Event::GeneralRef(r)) if in_t => match r.resolve_char_ref() {
                Ok(Some(c)) => buf.push_char(c),
                _ => match &*r {
                    "lt" => buf.push_char('<'),
                    "gt" => buf.push_char('>'),
                    "amp" => buf.push_char('&'),
                    "quot" => buf.push_char('"'),
                    "apos" => buf.push_char('\''),
                    _ => {}
                },
            },
            Ok(Event::Eof) | Err(_) => return,
            _ => {}
        }
        tmp.clear();
    }
}

/// docProps/core.xml の主要な項目を metadata に入れる。
fn read_core_properties(archive: &mut Archive, raw: &mut Raw) {
    let Some(xml) = read_entry(archive, "docProps/core.xml") else { return };
    let mut reader = XmlReader::from_reader(xml.as_slice());
    let mut tmp = Vec::new();
    let mut current: Option<&'static str> = None;
    loop {
        match reader.read_event_into(&mut tmp) {
            Ok(Event::Start(e)) => {
                current = match e.local_name().as_ref() {
                    "title" => Some("タイトル"),
                    "subject" => Some("件名"),
                    "creator" => Some("作成者"),
                    "created" => Some("作成日時"),
                    "modified" => Some("更新日時"),
                    _ => None,
                };
            }
            Ok(Event::Text(t)) => {
                if let Some(key) = current {
                    raw.meta(key, &t);
                }
            }
            Ok(Event::End(_)) => current = None,
            Ok(Event::Eof) | Err(_) => return,
            _ => {}
        }
        tmp.clear();
    }
}

pub(crate) fn extract_docx(path: &Path, options: &ExtractOptions) -> Result<Raw, String> {
    let mut archive = open_archive(path)?;
    let xml = read_entry(&mut archive, "word/document.xml")
        .ok_or("Word ファイルの本文（word/document.xml）が見つかりません。")?;
    let mut raw = Raw::default();
    let mut buf = TextBuf::new(options.max_chars);
    xml_paragraph_text(&xml, &mut buf);
    raw.cut = buf.full;
    raw.text = buf.s;
    read_core_properties(&mut archive, &mut raw);
    Ok(raw)
}

pub(crate) fn extract_pptx(path: &Path, options: &ExtractOptions) -> Result<Raw, String> {
    let mut archive = open_archive(path)?;
    let mut slides: Vec<(u32, String)> = archive
        .file_names()
        .filter_map(|name| name.ok())
        .filter_map(|name| {
            let num = name.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?;
            Some((num.parse::<u32>().ok()?, name.to_string()))
        })
        .collect();
    if slides.is_empty() {
        return Err("PowerPoint ファイルのスライドが見つかりません。".into());
    }
    slides.sort();
    let mut raw = Raw::default();
    let mut buf = TextBuf::new(options.max_chars);
    for (num, name) in &slides {
        if buf.full {
            break;
        }
        if let Some(xml) = read_entry(&mut archive, name) {
            buf.line(&format!("【スライド {num}】"));
            xml_paragraph_text(&xml, &mut buf);
        }
    }
    raw.cut = buf.full;
    raw.text = buf.s;
    raw.meta("スライド数", &slides.len().to_string());
    read_core_properties(&mut archive, &mut raw);
    Ok(raw)
}

pub(crate) fn extract_excel(path: &Path, options: &ExtractOptions) -> Result<Raw, String> {
    let mut workbook = open_workbook_auto(path)
        .map_err(|e| format!("Excel ファイルを開けませんでした（破損、またはパスワード付きの可能性があります）: {e}"))?;
    let names = workbook.sheet_names();
    let mut raw = Raw::default();
    raw.meta("シート名", &names.join(" / "));
    let mut buf = TextBuf::new(options.max_chars);
    'sheets: for name in &names {
        if buf.full {
            break;
        }
        let range = match workbook.worksheet_range(name) {
            Ok(r) => r,
            Err(e) => {
                raw.notes.push(format!("シート「{name}」を読み取れませんでした: {e}"));
                continue;
            }
        };
        buf.line(&format!("■ シート: {name}"));
        for (row_index, row) in range.rows().enumerate() {
            if row_index >= MAX_SHEET_ROWS {
                raw.cut = true;
                raw.notes.push(format!("シート「{name}」は {MAX_SHEET_ROWS} 行目までを読み取りました。"));
                break;
            }
            let cells: Vec<String> = row.iter().map(cell_text).collect();
            if cells.iter().all(|c| c.is_empty()) {
                continue;
            }
            buf.line(&cells.join("\t"));
            if buf.full {
                break 'sheets;
            }
        }
    }
    raw.cut |= buf.full;
    raw.text = buf.s;
    Ok(raw)
}

fn cell_text(data: &Data) -> String {
    match data {
        // as_datetime はブックの日付システム（1900 年／1904 年）を考慮して変換する。
        // 範囲外の値（壊れたブックなど）は変換すると止まることがあるので、数値のまま出す。
        Data::DateTime(dt) if dt.is_datetime() && !excel_date_in_range(dt.as_f64()) => dt.as_f64().to_string(),
        Data::DateTime(dt) if dt.is_datetime() => match dt.as_datetime() {
            Some(datetime) => datetime_text(datetime),
            None => excel_serial_to_text(dt.as_f64()),
        },
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
        other => other.to_string(),
    }
}

fn datetime_text(datetime: chrono::NaiveDateTime) -> String {
    use chrono::Timelike;
    if datetime.hour() == 0 && datetime.minute() == 0 {
        datetime.format("%Y-%m-%d").to_string()
    } else {
        datetime.format("%Y-%m-%d %H:%M").to_string()
    }
}

/// Excel で日付として扱える範囲のシリアル値か（1900-01-00 〜 9999-12-31。1904 年日付システムの分も含む）。
fn excel_date_in_range(serial: f64) -> bool {
    serial.is_finite() && (-1_462.0..2_958_466.0).contains(&serial)
}

/// Excel のシリアル値を `yyyy-MM-dd`（時刻があれば ` HH:mm`）にする。
fn excel_serial_to_text(serial: f64) -> String {
    if !excel_date_in_range(serial) {
        return serial.to_string();
    }
    // 分単位に丸める（23:59:59.9 が 24:00 にならないよう、日付ごと繰り上げる）。
    let minutes = (serial * 1_440.0).round() as i64;
    let (days, minute) = (minutes.div_euclid(1_440), minutes.rem_euclid(1_440));
    let secs = minute * 60;
    let base = chrono::NaiveDate::from_ymd_opt(1899, 12, 30).expect("固定の日付");
    let Some(date) = chrono::TimeDelta::try_days(days).and_then(|d| base.checked_add_signed(d)) else {
        return serial.to_string();
    };
    if secs == 0 {
        date.format("%Y-%m-%d").to_string()
    } else {
        format!("{} {:02}:{:02}", date.format("%Y-%m-%d"), secs / 3600, (secs % 3600) / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excel_dates_follow_the_1904_system() {
        use calamine::{ExcelDateTime, ExcelDateTimeType};
        let in_1900 = Data::DateTime(ExcelDateTime::new(46113.0, ExcelDateTimeType::DateTime, false));
        let in_1904 = Data::DateTime(ExcelDateTime::new(46113.0 - 1462.0, ExcelDateTimeType::DateTime, true));
        assert_eq!(cell_text(&in_1900), "2026-04-01");
        assert_eq!(cell_text(&in_1904), "2026-04-01");
        let with_time = Data::DateTime(ExcelDateTime::new(46113.5, ExcelDateTimeType::DateTime, false));
        assert_eq!(cell_text(&with_time), "2026-04-01 12:00");
    }
    use crate::extract::extract;
    use crate::model::FileKind;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn options() -> ExtractOptions {
        ExtractOptions { max_chars: 2000, max_images: 0, pdfium_dll: None }
    }

    fn make_zip(path: &Path, files: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, body) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    const CORE: &str = r#"<?xml version="1.0" encoding="UTF-8"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/"><dc:title>四半期報告</dc:title><dc:creator>user1</dc:creator><dcterms:created>2024-04-01T09:00:00Z</dcterms:created></cp:coreProperties>"#;

    #[test]
    fn docx_text_and_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.docx");
        let doc = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr><w:r><w:t>見積書</w:t></w:r></w:p><w:p><w:r><w:t>A&amp;B 株式会社</w:t></w:r><w:r><w:tab/><w:t>御中</w:t></w:r></w:p></w:body></w:document>"#;
        make_zip(&path, &[("word/document.xml", doc), ("docProps/core.xml", CORE)]);
        let out = extract(&path, FileKind::Word, &options()).unwrap();
        assert_eq!(out.text, "見積書\nA&B 株式会社\t御中");
        assert!(out.metadata.iter().any(|m| m.key == "タイトル" && m.value == "四半期報告"));
        assert!(out.metadata.iter().any(|m| m.key == "作成者" && m.value == "user1"));
        assert!(out.metadata.iter().any(|m| m.key == "作成日時"));
    }

    #[test]
    fn pptx_slides_in_numeric_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pptx");
        let slide = |t: &str| {
            format!(r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#)
        };
        let s2 = slide("二枚目");
        let s10 = slide("十枚目");
        let s1 = slide("表紙");
        make_zip(
            &path,
            &[("ppt/slides/slide10.xml", &s10), ("ppt/slides/slide2.xml", &s2), ("ppt/slides/slide1.xml", &s1), ("docProps/core.xml", CORE)],
        );
        let out = extract(&path, FileKind::PowerPoint, &options()).unwrap();
        let first = out.text.find("表紙").unwrap();
        let second = out.text.find("二枚目").unwrap();
        let tenth = out.text.find("十枚目").unwrap();
        assert!(first < second && second < tenth, "{}", out.text);
        assert!(out.text.contains("【スライド 2】"));
        assert!(out.metadata.iter().any(|m| m.key == "スライド数" && m.value == "3"));
    }

    #[test]
    fn xlsx_cells_with_sheet_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.xlsx");
        let files = [
            ("[Content_Types].xml", r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
            ("_rels/.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ("xl/workbook.xml", r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="請求一覧" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/worksheets/sheet1.xml", r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>取引先</t></is></c><c r="B1" t="inlineStr"><is><t>金額</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>株式会社テスト</t></is></c><c r="B2"><v>12000</v></c></row></sheetData></worksheet>"#),
        ];
        make_zip(&path, &files);
        let out = extract(&path, FileKind::Excel, &options()).unwrap();
        assert!(out.text.contains("■ シート: 請求一覧"), "{}", out.text);
        assert!(out.text.contains("取引先\t金額"), "{}", out.text);
        assert!(out.text.contains("株式会社テスト\t12000"), "{}", out.text);
        assert!(out.metadata.iter().any(|m| m.key == "シート名" && m.value == "請求一覧"));
    }

    #[test]
    fn excel_serial_dates() {
        assert_eq!(excel_serial_to_text(45292.0), "2024-01-01");
        assert_eq!(excel_serial_to_text(45292.5), "2024-01-01 12:00");
        // 範囲外・非数でも止まらない
        assert_eq!(excel_serial_to_text(1e300), 1e300f64.to_string());
        assert_eq!(excel_serial_to_text(f64::NEG_INFINITY), "-inf");
        assert_eq!(excel_serial_to_text(45292.99999), "2024-01-02");
        assert_eq!(cell_text(&Data::DateTime(calamine::ExcelDateTime::new(-1e300, calamine::ExcelDateTimeType::DateTime, false))), (-1e300f64).to_string());
    }
}
