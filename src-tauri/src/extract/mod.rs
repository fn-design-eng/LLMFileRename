//! ファイルの中身の取り出し。
//!
//! 各形式の取り出しは `text` / `office` / `pdf` / `cad` に分け、ここで
//! 空白の圧縮と文字数の切り詰めをまとめて行う。
#![allow(dead_code)]

mod cad;
mod image;
mod office;
mod pdf;
mod text;
mod visual;

pub use visual::{visual_source, View, VisualSource, MAX_VIEW_CALLS};

use std::path::{Path, PathBuf};

use crate::model::{ExtractedContent, FileKind, MetaField};

pub struct ExtractOptions {
    pub max_chars: usize,
    pub max_images: usize,
    pub pdfium_dll: Option<PathBuf>,
}

/// 拡張子（小文字・ドットなし）からファイルの種類を返す。
pub fn classify(extension: &str) -> FileKind {
    match extension.trim_start_matches('.').to_ascii_lowercase().as_str() {
        "txt" | "md" | "csv" | "tsv" | "log" | "json" | "xml" | "html" | "htm" | "ini" | "yaml"
        | "yml" => FileKind::Text,
        "docx" => FileKind::Word,
        "xlsx" | "xlsm" | "xls" | "ods" => FileKind::Excel,
        "pptx" => FileKind::PowerPoint,
        "pdf" => FileKind::Pdf,
        "dxf" => FileKind::Dxf,
        "dwg" => FileKind::Dwg,
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "gif" | "webp" => FileKind::Image,
        _ => FileKind::Unsupported,
    }
}

/// ファイルの中身を取り出す。同期処理なので、呼び出し側で `spawn_blocking` すること。
pub fn extract(path: &Path, kind: FileKind, options: &ExtractOptions) -> Result<ExtractedContent, String> {
    let mut raw = match kind {
        FileKind::Text => text::extract(path, options)?,
        FileKind::Word => office::extract_docx(path, options)?,
        FileKind::Excel => office::extract_excel(path, options)?,
        FileKind::PowerPoint => office::extract_pptx(path, options)?,
        FileKind::Pdf => pdf::extract(path, options)?,
        FileKind::Dxf => cad::extract(path, false, options)?,
        FileKind::Dwg => cad::extract(path, true, options)?,
        FileKind::Image => image::extract(path, options)?,
        FileKind::Unsupported => return Err(unsupported_message(path)),
    };
    Ok(raw.finish(options.max_chars))
}

fn unsupported_message(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "doc" => "旧形式の Word ファイル（.doc）は中身を読み取れません。.docx で保存し直してください。".into(),
        "ppt" => "旧形式の PowerPoint ファイル（.ppt）は中身を読み取れません。.pptx で保存し直してください。".into(),
        "" => "拡張子がないため、中身を読み取れません。".into(),
        other => format!("この形式（.{other}）の中身は読み取れません。"),
    }
}

// ---------------------------------------------------------------------------
// 共通部品
// ---------------------------------------------------------------------------

/// 各形式の取り出し結果（切り詰め前）。
#[derive(Default)]
pub(crate) struct Raw {
    pub text: String,
    /// 取り出し中に上限へ達して打ち切ったか。
    pub cut: bool,
    pub metadata: Vec<MetaField>,
    pub images: Vec<Vec<u8>>,
    pub notes: Vec<String>,
}

impl Raw {
    pub fn meta(&mut self, key: &str, value: &str) {
        let value = value.trim();
        if !value.is_empty() {
            self.metadata.push(MetaField { key: key.to_string(), value: value.to_string() });
        }
    }

    fn finish(&mut self, max_chars: usize) -> ExtractedContent {
        let (text, over) = compact_and_truncate(&self.text, max_chars);
        let images = std::mem::take(&mut self.images);
        ExtractedContent {
            text,
            truncated: self.cut || over,
            metadata: std::mem::take(&mut self.metadata),
            image_count: images.len(),
            images,
            notes: std::mem::take(&mut self.notes),
        }
    }
}

/// 取り出し中の本文バッファ。上限を超えたら `full` になり、呼び出し側は読み取りを止める。
pub(crate) struct TextBuf {
    pub s: String,
    chars: usize,
    cap: usize,
    pub full: bool,
}

impl TextBuf {
    /// 空白の圧縮で減る分を見込んで、最大文字数の数倍まで集める。
    pub fn new(max_chars: usize) -> Self {
        Self { s: String::new(), chars: 0, cap: max_chars.saturating_mul(3).saturating_add(1000), full: false }
    }

    pub fn push_str(&mut self, text: &str) {
        if self.full {
            return;
        }
        self.s.push_str(text);
        self.chars += text.chars().count();
        if self.chars >= self.cap {
            self.full = true;
        }
    }

    pub fn push_char(&mut self, c: char) {
        let mut buf = [0u8; 4];
        self.push_str(c.encode_utf8(&mut buf));
    }

    pub fn line(&mut self, text: &str) {
        self.push_str(text);
        self.push_char('\n');
    }
}

/// 空白の連続を圧縮し、`max_chars` 文字で切り詰める。戻り値の bool は切り詰めたか。
pub(crate) fn compact_and_truncate(input: &str, max_chars: usize) -> (String, bool) {
    let mut out = String::with_capacity(input.len().min(max_chars.saturating_mul(4)));
    let mut blank_run = 0usize;
    for raw_line in input.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let mut line = String::with_capacity(raw_line.len());
        let mut prev_space = false;
        for c in raw_line.chars() {
            if c == '\u{3000}' || c == ' ' || c == '\u{a0}' {
                if !prev_space {
                    line.push(' ');
                }
                prev_space = true;
            } else if c == '\t' {
                // 表のセル区切りは残す。
                line.push('\t');
                prev_space = true;
            } else if c.is_control() {
                continue;
            } else {
                line.push(c);
                prev_space = false;
            }
        }
        let line = line.trim_matches(|c| c == ' ' || c == '\t');
        if line.is_empty() {
            blank_run += 1;
            if blank_run == 1 && !out.is_empty() {
                out.push('\n');
            }
            continue;
        }
        blank_run = 0;
        out.push_str(line);
        out.push('\n');
    }
    let trimmed = out.trim_end().to_string();
    match trimmed.char_indices().nth(max_chars) {
        Some((idx, _)) => (trimmed[..idx].trim_end().to_string(), true),
        None => (trimmed, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_extensions() {
        assert_eq!(classify("pdf"), FileKind::Pdf);
        assert_eq!(classify("DOCX"), FileKind::Word);
        assert_eq!(classify("xls"), FileKind::Excel);
        assert_eq!(classify("dwg"), FileKind::Dwg);
        assert_eq!(classify("doc"), FileKind::Unsupported);
        assert_eq!(classify(""), FileKind::Unsupported);
    }

    #[test]
    fn compact_collapses_whitespace_and_truncates() {
        let (t, cut) = compact_and_truncate("a   b\u{3000}\u{3000}c\r\n\r\n\r\n\r\nd\t\te  \n", 100);
        assert_eq!(t, "a b c\n\nd\t\te");
        assert!(!cut);
        let (t, cut) = compact_and_truncate("あいうえお", 3);
        assert_eq!(t, "あいう");
        assert!(cut);
    }

    #[test]
    fn unsupported_returns_error() {
        let opts = ExtractOptions { max_chars: 100, max_images: 0, pdfium_dll: None };
        let err = extract(Path::new("x.doc"), FileKind::Unsupported, &opts).unwrap_err();
        assert!(err.contains(".docx"));
    }
}
