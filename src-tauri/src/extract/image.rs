//! 画像ファイル（TIFF・PNG・JPEG・BMP・GIF・WebP）。
//!
//! 画像そのものを縮小して LLM に見せる（文字は LLM が画像から読む）。
//! 細かい文字が読めないときは、LLM が MCP の `view_region` で範囲を指定し、
//! 元の解像度で切り出した画像を受け取れる（拡大したい場所は画像ごとに違うため）。

use std::path::Path;

use image::{
    codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder},
    imageops::FilterType,
    DynamicImage, ExtendedColorType, GenericImageView, ImageEncoder, ImageReader,
};

use super::{ExtractOptions, Raw};

/// LLM に送る画像の長辺の上限（これより大きい画像は縮小する）。
const MAX_EDGE: u32 = 1568;
/// 画像を読むときのメモリーの上限（大きな TIFF 図面でも読めるように既定より広げる）。
const MAX_ALLOC: u64 = 1024 * 1024 * 1024;

pub fn extract(path: &Path, options: &ExtractOptions) -> Result<Raw, String> {
    if options.max_images == 0 {
        return Err("画像ファイルは画像のまま LLM に送ります。接続の設定で「送る画像の最大枚数」を 1 以上にしてください。".into());
    }
    let (image, format) = open(path)?;
    let (width, height) = image.dimensions();

    let mut raw = Raw::default();
    if let Some(format) = &format {
        raw.meta("画像の形式", format);
    }
    raw.meta("画像の大きさ", &format!("{width} × {height} ピクセル"));
    if matches!(format.as_deref(), Some("TIFF")) {
        raw.notes.push("TIFF に複数のページがある場合は、1 ページ目だけを送ります。".into());
    }
    raw.images.push(encode_png(&fit(&image))?);
    if width.max(height) > MAX_EDGE {
        raw.notes.push(format!(
            "添付の画像は縮小しています（長辺 {MAX_EDGE} ピクセル）。図面の表題欄などの細かい文字が読み取れないときは、ツール `{}` で範囲を指定すると、元の解像度で切り出した画像を確認できます（必要なときだけ、{} 回まで）。",
            crate::llm::REGION_TOOL,
            crate::llm::MAX_REGION_CALLS
        ));
    }
    Ok(raw)
}

/// 画像を開く（形式は中身から判別）。戻り値の 2 つ目は形式名（例 `TIFF`）。
fn open(path: &Path) -> Result<(DynamicImage, Option<String>), String> {
    let mut reader = ImageReader::open(path)
        .map_err(|e| format!("画像を開けませんでした: {e}"))?
        .with_guessed_format()
        .map_err(|e| format!("画像の形式を判別できませんでした: {e}"))?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let format = reader.format().map(|f| format!("{f:?}").to_uppercase());
    let image = reader.decode().map_err(|e| format!("画像を読み取れませんでした: {e}"))?;
    Ok((image, format))
}

/// LLM が範囲を指定して、元の解像度の画像を切り出すための元画像（MCP の `view_region` 用）。
/// 最初に切り出すときに読み込み、同じファイルの間は使い回す。
pub struct RegionSource {
    path: std::path::PathBuf,
    image: std::sync::OnceLock<Result<DynamicImage, String>>,
}

/// 切り出した画像（PNG）と、その説明。
pub struct Region {
    pub png: Vec<u8>,
    pub description: String,
}

impl RegionSource {
    pub fn new(path: &Path) -> Self {
        Self { path: path.to_path_buf(), image: std::sync::OnceLock::new() }
    }

    /// `x`・`y`・`width`・`height` は画像全体に対する 0〜1 の割合（左上が 0, 0）。
    pub fn crop(&self, x: f64, y: f64, width: f64, height: f64) -> Result<Region, String> {
        let ok = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
        if !(ok(x) && ok(y) && ok(width) && ok(height)) || width <= 0.0 || height <= 0.0 {
            return Err("x, y, width, height must be numbers between 0 and 1 (fractions of the whole image; width and height > 0).".into());
        }
        let image = self.image.get_or_init(|| open(&self.path).map(|(image, _)| image)).as_ref().map_err(Clone::clone)?;
        let (w, h) = image.dimensions();
        let left = ((x * w as f64) as u32).min(w.saturating_sub(1));
        let top = ((y * h as f64) as u32).min(h.saturating_sub(1));
        let cw = ((width * w as f64).round() as u32).clamp(1, w - left);
        let ch = ((height * h as f64).round() as u32).clamp(1, h - top);
        let part = image.crop_imm(left, top, cw, ch);
        let shown = fit(&part);
        let png = encode_png(&shown)?;
        let (sw, sh) = shown.dimensions();
        Ok(Region {
            png,
            description: format!(
                "Region x={left}..{} y={top}..{} of {w}x{h} pixels (shown at {sw}x{sh}).",
                left + cw,
                top + ch
            ),
        })
    }
}

/// 長辺が `MAX_EDGE` を超えれば縮小する。
fn fit(image: &DynamicImage) -> DynamicImage {
    let (w, h) = image.dimensions();
    if w.max(h) <= MAX_EDGE {
        image.clone()
    } else {
        image.resize(MAX_EDGE, MAX_EDGE, FilterType::Triangle)
    }
}

fn encode_png(image: &DynamicImage) -> Result<Vec<u8>, String> {
    let rgb = image.to_rgb8();
    let (w, h) = rgb.dimensions();
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, PngFilter::Sub)
        .write_image(&rgb, w, h, ExtendedColorType::Rgb8)
        .map_err(|e| format!("PNG を作成できませんでした: {e}"))?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayImage, Luma};

    fn options(max_images: usize) -> ExtractOptions {
        ExtractOptions { max_chars: 1000, max_images, pdfium_dll: None }
    }

    #[test]
    fn small_image_is_sent_as_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        GrayImage::from_pixel(200, 100, Luma([255])).save(&path).unwrap();
        let raw = extract(&path, &options(2)).unwrap();
        assert_eq!(raw.images.len(), 1);
        assert!(raw.metadata.iter().any(|m| m.value == "200 × 100 ピクセル"));
        let sent = image::load_from_memory(&raw.images[0]).unwrap();
        assert_eq!(sent.dimensions(), (200, 100));
    }

    #[test]
    fn large_tiff_is_shrunk_and_region_can_be_cropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drawing.tif");
        GrayImage::from_pixel(4000, 3000, Luma([255])).save(&path).unwrap();
        let raw = extract(&path, &options(2)).unwrap();
        assert_eq!(raw.images.len(), 1);
        let whole = image::load_from_memory(&raw.images[0]).unwrap();
        assert_eq!(whole.dimensions().0, MAX_EDGE);
        assert!(raw.metadata.iter().any(|m| m.value == "TIFF"));
        assert!(raw.notes.iter().any(|n| n.contains("view_region")));
        assert!(extract(&path, &options(0)).is_err());

        // 右下 25% × 25% を切り出すと、元の解像度（1000 × 750）のまま返る
        let source = RegionSource::new(&path);
        let region = source.crop(0.75, 0.75, 0.25, 0.25).unwrap();
        assert_eq!(image::load_from_memory(&region.png).unwrap().dimensions(), (1000, 750));
        assert!(region.description.contains("x=3000..4000"));
        // 範囲外はクリップし、不正な値はエラー
        assert!(source.crop(0.9, 0.9, 0.5, 0.5).is_ok());
        assert!(source.crop(-0.1, 0.0, 0.5, 0.5).is_err());
        assert!(source.crop(0.0, 0.0, 0.0, 0.5).is_err());
    }
}
