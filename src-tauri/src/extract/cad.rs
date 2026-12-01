//! DXF / DWG の取り出し（acadrust）。
//!
//! 表題欄は多くの場合 INSERT（ブロック参照）の ATTRIB（属性値）に入っているため、
//! 属性値を「タグ名 = 値」として本文とメタデータの両方に出す。そのほか TEXT・MTEXT・
//! 寸法の文字上書き・引出線の文字・表のセルを集める。

use std::{collections::HashSet, panic::AssertUnwindSafe, path::Path};

use acadrust::{
    entities::dimension::Dimension, CadDocument, DwgReader, DxfReader, EntityType,
};

use super::{ExtractOptions, Raw, TextBuf};

/// 属性値を metadata に入れる最大件数。
const MAX_ATTR_META: usize = 80;

pub(crate) fn extract(path: &Path, is_dwg: bool, options: &ExtractOptions) -> Result<Raw, String> {
    let label = if is_dwg { "DWG" } else { "DXF" };
    // 壊れたファイルで読み取り側が panic しても、アプリごと落とさない。
    let doc = std::panic::catch_unwind(AssertUnwindSafe(|| read_document(path, is_dwg)))
        .map_err(|_| format!("{label} ファイルの読み取り中に問題が起きました（対応していない形式の可能性があります）。"))?
        .map_err(|e| format!("{label} ファイルを読み取れませんでした: {e}"))?;
    Ok(collect(&doc, options))
}

fn read_document(path: &Path, is_dwg: bool) -> Result<CadDocument, String> {
    if is_dwg {
        let mut reader = DwgReader::from_file(path).map_err(|e| e.to_string())?;
        reader.read().map_err(|e| e.to_string())
    } else {
        DxfReader::from_file(path).map_err(|e| e.to_string())?.read().map_err(|e| e.to_string())
    }
}

/// 取り出した属性・文字をまとめる入れ物。
struct Collector {
    attributes: Vec<(String, String, String)>, // (ブロック名, タグ, 値)
    texts: Vec<String>,
    seen_text: HashSet<String>,
    seen_attr: HashSet<(String, String)>,
    count: usize,
}

impl Collector {
    fn add_text(&mut self, text: &str) {
        let t = strip_mtext(text);
        let t = t.trim();
        if t.is_empty() || self.texts.len() >= 5000 {
            return;
        }
        if self.seen_text.insert(t.to_string()) {
            self.texts.push(t.to_string());
        }
    }

    fn add_attribute(&mut self, block: &str, tag: &str, value: &str) {
        let value = strip_mtext(value);
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        if self.seen_attr.insert((tag.to_string(), value.to_string())) {
            self.attributes.push((block.to_string(), tag.trim().to_string(), value.to_string()));
        }
    }

    fn visit(&mut self, entity: &EntityType) {
        self.count += 1;
        match entity {
            EntityType::Text(t) => self.add_text(&t.value),
            EntityType::MText(t) => self.add_text(&t.value),
            EntityType::Insert(insert) => {
                for attr in &insert.attributes {
                    let value = match (&attr.embedded_mtext, attr.value.trim().is_empty()) {
                        (Some(m), true) => m.value.clone(),
                        _ => attr.value.clone(),
                    };
                    self.add_attribute(&insert.block_name, &attr.tag, &value);
                }
            }
            EntityType::AttributeEntity(attr) => {
                self.add_attribute("", &attr.tag, &attr.value);
            }
            EntityType::Dimension(dim) => {
                let base = Dimension::base(dim);
                if let Some(user) = base.user_text.as_deref() {
                    if user.trim() != "<>" {
                        self.add_text(user);
                    }
                }
                if base.text.trim() != "<>" {
                    self.add_text(&base.text);
                }
            }
            EntityType::MultiLeader(ml) => {
                if ml.context.has_text_contents {
                    self.add_text(&ml.context.text_string);
                }
            }
            EntityType::Table(table) => {
                for row in &table.rows {
                    let cells: Vec<String> = row
                        .cells
                        .iter()
                        .map(|cell| {
                            cell.contents
                                .iter()
                                .map(|c| {
                                    let v = if c.value.formatted_value.trim().is_empty() {
                                        &c.value.text
                                    } else {
                                        &c.value.formatted_value
                                    };
                                    strip_mtext(v).trim().to_string()
                                })
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .collect();
                    if cells.iter().any(|c| !c.is_empty()) {
                        self.add_text(&cells.join("\t"));
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect(doc: &CadDocument, options: &ExtractOptions) -> Raw {
    let mut c = Collector {
        attributes: Vec::new(),
        texts: Vec::new(),
        seen_text: HashSet::new(),
        seen_attr: HashSet::new(),
        count: 0,
    };

    // モデル空間 → 配置（ペーパー空間）→ ほかのブロック定義の順に見る。
    // 寸法・表が自動生成する無名ブロック（*D, *T）は元の図形と重複するので除く。
    let mut names: Vec<String> = doc.block_records.iter().map(|b| b.name.clone()).collect();
    let rank = |n: &str| {
        if n.eq_ignore_ascii_case("*Model_Space") {
            0
        } else if n.to_ascii_lowercase().starts_with("*paper_space") {
            1
        } else {
            2
        }
    };
    names.sort_by_key(|n| rank(n));
    for name in &names {
        let upper = name.to_ascii_uppercase();
        if upper.starts_with("*D") || upper.starts_with("*T") {
            continue;
        }
        for entity in doc.entities_in_block(name) {
            c.visit(entity);
        }
    }
    if c.count == 0 {
        // ブロックの対応付けが取れない場合は、全図形を順に見る。
        for entity in doc.entities() {
            c.visit(entity);
        }
    }

    let mut raw = Raw::default();
    let mut buf = TextBuf::new(options.max_chars);
    if !c.attributes.is_empty() {
        buf.line("【属性値（表題欄など）】");
        for (block, tag, value) in &c.attributes {
            if block.is_empty() || block.starts_with('*') {
                buf.line(&format!("{tag} = {value}"));
            } else {
                buf.line(&format!("{block} / {tag} = {value}"));
            }
        }
        buf.push_char('\n');
    }
    if !c.texts.is_empty() {
        buf.line("【図面内の文字】");
        for t in &c.texts {
            buf.line(t);
            if buf.full {
                break;
            }
        }
    }
    raw.cut = buf.full;
    raw.text = buf.s;
    for (_, tag, value) in c.attributes.iter().take(MAX_ATTR_META) {
        raw.meta(tag, value);
    }
    if c.attributes.is_empty() && c.texts.is_empty() {
        raw.notes.push("図面から文字や属性値を取り出せませんでした（図形のみの可能性があります）。".into());
    }
    raw
}

/// MTEXT の書式コードを取り除いて、素の文字列にする。
pub(crate) fn strip_mtext(input: &str) -> String {
    if !input.contains(['\\', '{', '}', '%']) {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '{' | '}' => i += 1,
            '%' if i + 2 < chars.len() && chars[i + 1] == '%' => {
                match chars[i + 2].to_ascii_lowercase() {
                    'c' => out.push('φ'),
                    'd' => out.push('°'),
                    'p' => out.push('±'),
                    'u' | 'o' => {}
                    _ => out.push_str(&chars[i..i + 3].iter().collect::<String>()),
                }
                i += 3;
            }
            '\\' if i + 1 < chars.len() => {
                let n = chars[i + 1];
                i += 2;
                match n {
                    'P' | 'p' | 'X' => out.push('\n'),
                    '~' => out.push(' '),
                    '\\' | '{' | '}' => out.push(n),
                    'L' | 'l' | 'O' | 'o' | 'K' | 'k' => {}
                    'U' | 'u' if chars.get(i) == Some(&'+') => {
                        let hex: String = chars[i + 1..].iter().take(4).collect();
                        if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                            out.push(ch);
                            i += 5;
                        }
                    }
                    'S' => {
                        // 分数・上下付き: \S上^下; または \S分子/分母;
                        let end = chars[i..].iter().position(|&x| x == ';').map(|p| i + p).unwrap_or(chars.len());
                        let body: String = chars[i..end].iter().collect();
                        out.push_str(&body.replace(['^', '#'], "/"));
                        i = (end + 1).min(chars.len());
                    }
                    'F' | 'f' | 'H' | 'h' | 'C' | 'c' | 'Q' | 'q' | 'W' | 'w' | 'A' | 'a' | 'T' | 't' => {
                        // パラメーター付きの指定は `;` まで読み飛ばす。
                        let end = chars[i..].iter().position(|&x| x == ';').map(|p| i + p + 1).unwrap_or(chars.len());
                        i = end;
                    }
                    other => out.push(other),
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::extract as extract_any;
    use crate::model::FileKind;
    use acadrust::{
        entities::{AttributeEntity, Insert, MText, Text},
        DwgWriter, DxfWriter, Vector3,
    };

    fn options() -> ExtractOptions {
        ExtractOptions { max_chars: 4000, max_images: 0, pdfium_dll: None }
    }

    #[test]
    fn strips_mtext_codes() {
        assert_eq!(strip_mtext("{\\fMS Gothic|b0;図面名称}\\P\\H2.5;A-101\\~改"), "図面名称\nA-101 改");
        assert_eq!(strip_mtext("\\U+00B1 %%c10 %%p0.1 \\S1^2;"), "± φ10 ±0.1 1/2");
        assert_eq!(strip_mtext("通常の文字"), "通常の文字");
    }

    /// 表題欄の INSERT（属性付き）・TEXT・MTEXT を含む小さな図面を作る。
    fn sample_doc() -> CadDocument {
        let mut doc = CadDocument::new();
        let mut insert = Insert::new("TITLEBLOCK", Vector3::new(0.0, 0.0, 0.0));
        insert.attributes.push(AttributeEntity::new("図面名称".into(), "第一ポンプ室 配管図".into()));
        insert.attributes.push(AttributeEntity::new("図面番号".into(), "P-0042".into()));
        insert.attributes.push(AttributeEntity::new("作成日".into(), "2024-05-20".into()));
        doc.add_entity(EntityType::Insert(insert)).unwrap();
        doc.add_entity(EntityType::Text(Text::with_value("縮尺 1/50", Vector3::new(10.0, 10.0, 0.0)))).unwrap();
        doc.add_entity(EntityType::MText(Box::new(MText::with_value("{\\fMS Gothic;備考}\\P改訂A", Vector3::new(20.0, 20.0, 0.0))))).unwrap();
        doc
    }

    fn assert_title_block(out: &crate::model::ExtractedContent) {
        assert!(out.text.contains("図面番号 = P-0042"), "{}", out.text);
        assert!(out.text.contains("縮尺 1/50"), "{}", out.text);
        assert!(out.text.contains("備考"), "{}", out.text);
        assert!(!out.text.contains("fMS"), "{}", out.text);
        assert!(out.metadata.iter().any(|m| m.key == "図面名称" && m.value == "第一ポンプ室 配管図"), "{:?}", out.metadata);
        assert!(out.metadata.iter().any(|m| m.key == "作成日" && m.value == "2024-05-20"));
    }

    #[test]
    fn dxf_roundtrip_title_block_attributes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.dxf");
        DxfWriter::new(&sample_doc()).write_to_file(&path).unwrap();
        let out = extract_any(&path, FileKind::Dxf, &options()).unwrap();
        assert_title_block(&out);
    }

    #[test]
    fn dwg_roundtrip_title_block_attributes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.dwg");
        DwgWriter::write_to_file(&path, &sample_doc()).unwrap();
        let out = extract_any(&path, FileKind::Dwg, &options()).unwrap();
        assert_title_block(&out);
    }

    /// 実ファイルのサンプル（環境変数 LLMFR_SAMPLE_DIR 内の *.dwg / *.dxf）を読めるか確認する。
    #[test]
    fn real_samples_if_available() {
        let Some(dir) = std::env::var_os("LLMFR_SAMPLE_DIR") else {
            eprintln!("LLMFR_SAMPLE_DIR が未設定のためスキップ");
            return;
        };
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let p = entry.path();
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let kind = match ext.as_str() {
                "dwg" => FileKind::Dwg,
                "dxf" => FileKind::Dxf,
                _ => continue,
            };
            let result = extract_any(&p, kind, &options());
            eprintln!(
                "{}: {}",
                p.file_name().unwrap().to_string_lossy(),
                match &result {
                    Ok(c) => format!("OK 文字 {} / 属性 {}", c.text.chars().count(), c.metadata.len()),
                    Err(e) => format!("エラー {e}"),
                }
            );
        }
    }
}
