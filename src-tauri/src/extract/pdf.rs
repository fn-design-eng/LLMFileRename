//! PDF の取り出し（pdfium-render）。文字がほとんど無いページは画像にして返す。

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use image::{
    codecs::png::{CompressionType, FilterType, PngEncoder},
    ExtendedColorType, ImageEncoder,
};
use pdfium_render::prelude::{
    PdfDocument, PdfDocumentMetadataTagType, PdfMatrix, PdfPage, PdfRenderConfig, PdfSecurityHandlerRevision,
    Pdfium, PdfiumLibraryBindings,
};

use super::{ExtractOptions, Raw, TextBuf};

/// 画像にするときの長辺の最大ピクセル数。
const MAX_RENDER_EDGE: i32 = 1_568;
/// 本文を読むページ数の上限。
const MAX_PAGES: usize = 300;
/// これより文字が少ないページは「文字がない」とみなして画像にする。
const MIN_TEXT_CHARS: usize = 20;
/// 範囲を拡大して描くときの解像度の上限（dpi）。小さな範囲を無意味に拡大しすぎないため。
const MAX_REGION_DPI: f32 = 600.0;

struct PdfiumRuntime {
    dll_path: PathBuf,
    pdfium: Pdfium,
}

// pdfium-render の `sync` は PDFium への呼び出しを直列化する。同時に初期化・破棄しないよう、
// 読み込んだバインディングはプロセスの間ずっと保持する。
static PDFIUM: OnceLock<Mutex<Option<PdfiumRuntime>>> = OnceLock::new();

fn with_pdfium<T>(dll: &Path, operation: impl FnOnce(&Pdfium) -> Result<T, String>) -> Result<T, String> {
    let state = PDFIUM.get_or_init(|| Mutex::new(None));
    let mut state = state.lock().map_err(|_| "PDFium の排他ロックを取得できませんでした。".to_string())?;
    let dll_path = fs::canonicalize(dll).unwrap_or_else(|_| dll.to_path_buf());

    if let Some(runtime) = state.as_ref() {
        if runtime.dll_path != dll_path {
            return Err("このプロセスでは別の pdfium.dll がすでに読み込まれています。".into());
        }
    } else {
        let bindings: Box<dyn PdfiumLibraryBindings> = Pdfium::bind_to_library(&dll_path)
            .map_err(|e| format!("pdfium.dll を読み込めませんでした: {e}"))?;
        *state = Some(PdfiumRuntime { dll_path, pdfium: Pdfium::new(bindings) });
    }
    let runtime = state.as_ref().expect("直前で初期化済み");
    operation(&runtime.pdfium)
}

/// 指定 → exe と同じフォルダ → 環境変数 LLMFR_PDFIUM_DLL の順で pdfium.dll を探す。
pub(crate) fn locate_dll(options: &ExtractOptions) -> Result<PathBuf, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = &options.pdfium_dll {
        candidates.push(p.clone());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("pdfium.dll"));
        }
    }
    if let Some(p) = std::env::var_os("LLMFR_PDFIUM_DLL") {
        candidates.push(PathBuf::from(p));
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| "pdfium.dll が見つかりません。実行ファイルと同じフォルダに pdfium.dll を置いてください。".to_string())
}

/// PDF の日付（`D:20240115103000+09'00'`）を `yyyy-MM-dd` 形式にする。読めなければそのまま返す。
fn pdf_date(value: &str) -> String {
    let digits = value.trim().trim_start_matches("D:");
    if digits.len() >= 8 && digits.as_bytes()[..8].iter().all(u8::is_ascii_digit) {
        let mut out = format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..8]);
        if digits.len() >= 12 && digits.as_bytes()[8..12].iter().all(u8::is_ascii_digit) {
            out.push_str(&format!(" {}:{}", &digits[8..10], &digits[10..12]));
        }
        out
    } else {
        value.trim().to_string()
    }
}

pub(crate) fn extract(path: &Path, options: &ExtractOptions) -> Result<Raw, String> {
    let dll = locate_dll(options)?;
    let bytes = fs::read(path).map_err(|e| format!("PDF を読み込めませんでした: {e}"))?;
    let mut raw = Raw::default();
    let mut buf = TextBuf::new(options.max_chars);
    let mut blank_pages: Vec<usize> = Vec::new();
    let mut skipped_blank = 0usize;

    with_pdfium(&dll, |pdfium| {
        let document = pdfium
            .load_pdf_from_byte_slice(&bytes, None)
            .map_err(|e| format!("PDF を開けませんでした（パスワード付き・破損の可能性があります）: {e}"))?;
        if let Ok(permissions) = document.permissions().security_handler_revision() {
            if !matches!(permissions, PdfSecurityHandlerRevision::Unprotected) {
                return Err("暗号化された PDF には対応していません。".into());
            }
        }

        let metadata = document.metadata();
        for (tag, key, is_date) in [
            (PdfDocumentMetadataTagType::Title, "タイトル", false),
            (PdfDocumentMetadataTagType::Author, "作成者", false),
            (PdfDocumentMetadataTagType::Subject, "件名", false),
            (PdfDocumentMetadataTagType::Keywords, "キーワード", false),
            (PdfDocumentMetadataTagType::CreationDate, "作成日時", true),
            (PdfDocumentMetadataTagType::ModificationDate, "更新日時", true),
        ] {
            if let Some(t) = metadata.get(tag) {
                let value = if is_date { pdf_date(t.value()) } else { t.value().to_string() };
                raw.meta(key, &value);
            }
        }

        let page_count = document.pages().len() as usize;
        raw.meta("ページ数", &page_count.to_string());
        let mut read_pages = 0usize;
        for index in 0..page_count.min(MAX_PAGES) {
            let page = document
                .pages()
                .get(index as u16)
                .map_err(|e| format!("{}ページ目を読み込めませんでした: {e}", index + 1))?;
            let text = page.text().map(|t| t.all()).unwrap_or_default();
            let visible = text.chars().filter(|c| !c.is_whitespace()).count();
            read_pages += 1;
            if visible < MIN_TEXT_CHARS {
                // 文字がほぼ無いページ（スキャン画像など）は画像で送る。
                if raw.images.len() < options.max_images {
                    let png = render_png(&page).map_err(|e| format!("{}ページ目を画像にできませんでした: {e}", index + 1))?;
                    raw.images.push(png);
                    blank_pages.push(index + 1);
                } else {
                    skipped_blank += 1;
                }
                if visible == 0 {
                    continue;
                }
            }
            if !buf.full {
                buf.line(&format!("【{}ページ目】", index + 1));
                buf.line(&text);
            }
            if buf.full && raw.images.len() >= options.max_images {
                break;
            }
        }
        if page_count > read_pages {
            raw.cut = true;
            raw.notes.push(format!("全 {page_count} ページのうち先頭の {read_pages} ページだけを読み取りました。"));
        }
        Ok(())
    })?;

    raw.cut |= buf.full;
    raw.text = buf.s;
    if !blank_pages.is_empty() {
        let list = blank_pages.iter().map(|p| p.to_string()).collect::<Vec<_>>().join("、");
        raw.notes.push(format!("{list}ページ目は文字がほとんど取れないため、画像で送ります。"));
    }
    if skipped_blank > 0 {
        raw.notes.push(format!("文字がほとんど取れないページがほかに {skipped_blank} ページありますが、画像の枚数の上限のため送りません。"));
    }
    if raw.text.trim().is_empty() && raw.images.is_empty() {
        raw.notes.push("文字を取り出せませんでした（画像のみの PDF の可能性があります）。".into());
    }
    Ok(raw)
}

/// PDF を開いて `operation` を行う（LLM がツールでページ・範囲の画像を求めたとき用）。
fn with_document<T>(
    dll: &Path,
    path: &Path,
    operation: impl FnOnce(&PdfDocument<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let bytes = fs::read(path).map_err(|e| format!("Could not read the PDF: {e}"))?;
    with_pdfium(dll, |pdfium| {
        let document = pdfium
            .load_pdf_from_byte_slice(&bytes, None)
            .map_err(|e| format!("Could not open the PDF: {e}"))?;
        operation(&document)
    })
}

/// 1 始まりのページ番号のページ。範囲外なら、使える範囲を伝えるエラー。
fn page_at<'a>(document: &'a PdfDocument<'_>, number: u32) -> Result<(PdfPage<'a>, u32), String> {
    let count = u32::from(document.pages().len());
    if number == 0 || number > count {
        return Err(format!("`page` must be between 1 and {count}."));
    }
    let page = document
        .pages()
        .get((number - 1) as u16)
        .map_err(|e| format!("Could not read page {number}: {e}"))?;
    Ok((page, count))
}

/// ページ全体を画像にする（長辺 `MAX_RENDER_EDGE`）。戻り値は PNG と説明。
pub(crate) fn page_view(dll: &Path, path: &Path, number: u32) -> Result<(Vec<u8>, String), String> {
    with_document(dll, path, |document| {
        let (page, count) = page_at(document, number)?;
        let png = render_png(&page)?;
        let (w, h) = (page.width().value, page.height().value);
        Ok((
            png,
            format!(
                "Page {number} of {count} ({:.0} x {:.0} mm), shown with the long edge at most {MAX_RENDER_EDGE} px.",
                w / 72.0 * 25.4,
                h / 72.0 * 25.4
            ),
        ))
    })
}

/// ページの一部（`x`・`y`・`width`・`height` はページに対する 0〜1 の割合、左上が 0, 0）を、
/// 長辺 `MAX_RENDER_EDGE` になるまで拡大して描く（最大 `MAX_REGION_DPI`）。
/// ページ全体を大きく描いてから切り抜くのではなく範囲だけを描くので、大きな図面でもメモリーを使わない。
pub(crate) fn region_view(
    dll: &Path,
    path: &Path,
    number: u32,
    (x, y, width, height): (f64, f64, f64, f64),
) -> Result<(Vec<u8>, String), String> {
    with_document(dll, path, |document| {
        let (page, _) = page_at(document, number)?;
        let (pw, ph) = (page.width().value, page.height().value);
        if !(pw > 0.0 && ph > 0.0) {
            return Err("The page has no size.".into());
        }
        let left = (x as f32 * pw).min(pw - 1.0).max(0.0);
        let top = (y as f32 * ph).min(ph - 1.0).max(0.0);
        let right = ((x + width) as f32 * pw).min(pw);
        let bottom = ((y + height) as f32 * ph).min(ph);
        let (rw, rh) = ((right - left).max(1.0), (bottom - top).max(1.0));
        let scale = (MAX_RENDER_EDGE as f32 / rw.max(rh)).min(MAX_REGION_DPI / 72.0);
        let (bw, bh) = (((rw * scale).round() as i32).max(1), ((rh * scale).round() as i32).max(1));
        // ページ（左上が原点・ポイント単位）→ 画像のピクセル: 拡大してから、範囲の左上を原点に移す。
        let config = PdfRenderConfig::new()
            .set_fixed_size(bw, bh)
            .render_form_data(false)
            .render_annotations(true)
            .set_text_smoothing(true)
            .apply_matrix(PdfMatrix::new(scale, 0.0, 0.0, scale, -left * scale, -top * scale))
            .map_err(|e| e.to_string())?;
        let image = page
            .render_with_config(&config)
            .map_err(|e| e.to_string())?
            .as_image()
            .into_rgb8();
        let png = encode_png(&image)?;
        Ok((
            png,
            format!(
                "Page {number}, region x={:.3}..{:.3} y={:.3}..{:.3} of the page, rendered at {:.0} dpi ({bw} x {bh} px).",
                left / pw,
                (left + rw).min(pw) / pw,
                top / ph,
                (top + rh).min(ph) / ph,
                scale * 72.0
            ),
        ))
    })
}

fn encode_png(image: &image::RgbImage) -> Result<Vec<u8>, String> {
    let (w, h) = image.dimensions();
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Sub)
        .write_image(image, w, h, ExtendedColorType::Rgb8)
        .map_err(|e| format!("PNG を作成できませんでした: {e}"))?;
    Ok(png)
}

fn render_png(page: &PdfPage<'_>) -> Result<Vec<u8>, String> {
    // 長辺が MAX_RENDER_EDGE になるように描く（小さなページも拡大する。A4 で約 190 dpi）。
    let long = page.width().value.max(page.height().value).max(1.0);
    let config = PdfRenderConfig::new()
        .scale_page_by_factor(MAX_RENDER_EDGE as f32 / long)
        .set_maximum_width(MAX_RENDER_EDGE)
        .set_maximum_height(MAX_RENDER_EDGE)
        .render_form_data(true)
        .render_annotations(true)
        .set_text_smoothing(true);
    let image = page
        .render_with_config(&config)
        .map_err(|e| e.to_string())?
        .as_image()
        .into_rgb8();
    encode_png(&image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::extract as extract_any;
    use crate::model::FileKind;

    #[test]
    fn date_formats() {
        assert_eq!(pdf_date("D:20240115103000+09'00'"), "2024-01-15 10:30");
        assert_eq!(pdf_date("D:20240115"), "2024-01-15");
        assert_eq!(pdf_date("不明"), "不明");
    }

    /// 1 ページ目に文字を入れた最小の PDF と、文字の無い 2 ページ目を作る。
    fn sample_pdf() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_string(),
            {
                let stream = "BT /F1 18 Tf 20 100 Td (Invoice No. 2024-0042 Total 120000 yen Test Corp) Tj ET";
                format!("<< /Length {} >>\nstream\n{}\nendstream", stream.len(), stream)
            },
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 6 0 R >>".to_string(),
            "<< /Length 0 >>\nstream\n\nendstream".to_string(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
            "<< /Title (Sample Title) /Author (user1) /CreationDate (D:20240115103000+09'00') >>".to_string(),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, body).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for o in &offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R /Info 8 0 R >>\nstartxref\n{}\n%%EOF\n", objects.len() + 1, xref).as_bytes(),
        );
        out
    }

    #[test]
    fn extracts_text_metadata_and_blank_page_image() {
        let Some(dll) = std::env::var_os("LLMFR_PDFIUM_DLL") else {
            eprintln!("LLMFR_PDFIUM_DLL が未設定のためスキップ");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        fs::write(&path, sample_pdf()).unwrap();
        let options = ExtractOptions { max_chars: 2000, max_images: 1, pdfium_dll: Some(PathBuf::from(dll)) };
        let out = extract_any(&path, FileKind::Pdf, &options).unwrap();
        assert!(out.text.contains("Invoice No. 2024-0042"), "{}", out.text);
        assert!(out.text.contains("【1ページ目】"));
        assert!(out.metadata.iter().any(|m| m.key == "タイトル" && m.value == "Sample Title"));
        assert!(out.metadata.iter().any(|m| m.key == "作成日時" && m.value.starts_with("2024-01-15")));
        assert_eq!(out.image_count, 1);
        assert_eq!(&out.images[0][1..4], b"PNG");
        assert!(out.notes.iter().any(|n| n.contains("2ページ目")), "{:?}", out.notes);

        // ページ全体の画像と、範囲を拡大した画像（文字は 1 ページ目の下から 100pt 付近＝上から半分あたり）
        let dll = PathBuf::from(std::env::var_os("LLMFR_PDFIUM_DLL").unwrap());
        let (png, text) = page_view(&dll, &path, 1).unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().width(), MAX_RENDER_EDGE as u32, "{text}");
        assert!(page_view(&dll, &path, 3).is_err());
        let dark = |png: &[u8]| image::load_from_memory(png).unwrap().to_luma8().pixels().filter(|p| p.0[0] < 128).count();
        let (top, _) = region_view(&dll, &path, 1, (0.0, 0.0, 1.0, 0.3)).unwrap();
        let (middle, text) = region_view(&dll, &path, 1, (0.0, 0.35, 0.5, 0.2)).unwrap();
        assert_eq!(dark(&top), 0, "上の余白に文字は無い");
        assert!(dark(&middle) > 100, "{text}");
        let size = image::load_from_memory(&middle).unwrap();
        assert_eq!((size.width(), size.height()), (1250, 333), "150 x 40 pt を 600 dpi で描く: {text}");
    }
}
