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
    if width == 0 || height == 0 {
        return Err("画像の大きさが 0 のため読み取れません。".into());
    }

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
        raw.notes.push(format!("添付の画像は縮小しています（長辺 {MAX_EDGE} ピクセル）。"));
    }
    Ok(raw)
}

/// 大きな画像を同時にいくつも展開するとメモリーを使い過ぎるので、展開は 1 枚ずつ行う。
static DECODE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 画像を開く（形式は中身から判別）。戻り値の 2 つ目は形式名（例 `TIFF`）。
pub(super) fn open(path: &Path) -> Result<(DynamicImage, Option<String>), String> {
    let _one_at_a_time = DECODE.lock().unwrap_or_else(|e| e.into_inner());
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    // ビット順が逆（FillOrder=2）の TIFF は、読み取りライブラリが対応していないので、
    // メモリー上で普通のビット順に直してから読む（ファイルは変更しない）。
    if let Some(bytes) = tiff_fill_order::normalized(path)? {
        let mut reader = ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Tiff);
        reader.limits(limits);
        let image = reader.decode().map_err(|e| format!("画像を読み取れませんでした: {e}"))?;
        return Ok((image, Some("TIFF".into())));
    }
    let mut reader = ImageReader::open(path)
        .map_err(|e| format!("画像を開けませんでした: {e}"))?
        .with_guessed_format()
        .map_err(|e| format!("画像の形式を判別できませんでした: {e}"))?;
    reader.limits(limits);
    let format = reader.format().map(|f| format!("{f:?}").to_uppercase());
    let image = reader.decode().map_err(|e| format!("画像を読み取れませんでした: {e}"))?;
    Ok((image, format))
}

/// TIFF の FillOrder（1 バイトの中のビットの詰め方）を直す。
///
/// FillOrder=2（下位ビットから詰める。複合機・FAX の CCITT 圧縮でよく使われる）は、
/// 読み取りライブラリ（tiff クレート）が対応しておらず、展開に失敗する。
/// 1 ページ目のデータ（ストリップ・タイル）のビット順を反転し、FillOrder を 1 に書き換えたものを作る。
mod tiff_fill_order {
    use std::{
        fs::File,
        io::{Read, Seek, SeekFrom},
        path::Path,
    };

    const FILL_ORDER: u16 = 266;
    const STRIP_OFFSETS: u16 = 273;
    const STRIP_BYTE_COUNTS: u16 = 279;
    const TILE_OFFSETS: u16 = 324;
    const TILE_BYTE_COUNTS: u16 = 325;
    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    /// 1 ページ目の項目の数の上限（壊れたファイルで大きく読まないため）。
    const MAX_ENTRIES: usize = 4096;
    /// ストリップ・タイルの数の上限（壊れたファイルで大きな表を作らないため）。
    const MAX_STRIPS: usize = 1_000_000;
    /// ビット順を直すために丸ごと読むファイルの大きさの上限（白黒の FAX 形式なら十分に小さい。
    /// 展開した画像の分は別に画像ライブラリの上限がかかるので、合計を抑えるため小さめにする）。
    const MAX_FILE: u64 = 256 * 1024 * 1024;

    #[derive(Clone, Copy)]
    struct Order {
        little: bool,
    }

    impl Order {
        fn u16(self, b: &[u8]) -> u16 {
            let a = [b[0], b[1]];
            if self.little { u16::from_le_bytes(a) } else { u16::from_be_bytes(a) }
        }
        fn u32(self, b: &[u8]) -> u32 {
            let a = [b[0], b[1], b[2], b[3]];
            if self.little { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }
        }
    }

    /// 1 ページ目の項目（12 バイトずつ）。`at` は項目のファイル内の位置。
    struct Entry {
        at: usize,
        tag: u16,
        kind: u16,
        count: u32,
    }

    /// FillOrder=2 の TIFF なら、直したバイト列を返す。それ以外（TIFF でない・FillOrder が 1・BigTIFF）は `None`。
    pub(super) fn normalized(path: &Path) -> Result<Option<Vec<u8>>, String> {
        let open_err = |e: std::io::Error| format!("画像を開けませんでした: {e}");
        let mut file = File::open(path).map_err(open_err)?;
        let mut head = [0u8; 8];
        if file.read_exact(&mut head).is_err() {
            return Ok(None);
        }
        let order = match &head[..4] {
            [b'I', b'I', 42, 0] => Order { little: true },
            [b'M', b'M', 0, 42] => Order { little: false },
            _ => return Ok(None),
        };
        let ifd = order.u32(&head[4..8]) as u64;
        // まず 1 ページ目の項目だけを読み、FillOrder が 2 かを確かめる（大きなファイルを丸ごと読まない）
        let mut count = [0u8; 2];
        if file.seek(SeekFrom::Start(ifd)).is_err() || file.read_exact(&mut count).is_err() {
            return Ok(None);
        }
        let n = (order.u16(&count) as usize).min(MAX_ENTRIES);
        let mut table = vec![0u8; n * 12];
        if file.read_exact(&mut table).is_err() {
            return Ok(None);
        }
        let entries: Vec<Entry> = table
            .chunks_exact(12)
            .enumerate()
            .map(|(i, e)| Entry { at: ifd as usize + 2 + i * 12, tag: order.u16(&e[0..2]), kind: order.u16(&e[2..4]), count: order.u32(&e[4..8]) })
            .collect();
        let Some(fill) = entries.iter().find(|e| e.tag == FILL_ORDER && e.kind == SHORT && e.count == 1) else {
            return Ok(None);
        };
        let index = (fill.at - ifd as usize - 2) + 8;
        if order.u16(&table[index..index + 2]) != 2 {
            return Ok(None);
        }

        // ファイル全体を読む（読み取り中に大きくなっても上限で止める）
        let too_large = || format!("ビット順を直す TIFF は {} MB までです。", MAX_FILE / 1024 / 1024);
        let size = file.metadata().map_err(open_err)?.len();
        if size > MAX_FILE {
            return Err(too_large());
        }
        let mut bytes = Vec::with_capacity(size as usize);
        file.seek(SeekFrom::Start(0)).map_err(open_err)?;
        (&mut file).take(MAX_FILE + 1).read_to_end(&mut bytes).map_err(open_err)?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(too_large());
        }
        if bytes.len() < fill.at + 10 {
            return Ok(None);
        }

        let values = |tag: u16| -> Option<Vec<u64>> {
            let e = entries.iter().find(|e| e.tag == tag)?;
            let width = match e.kind {
                SHORT => 2,
                LONG => 4,
                _ => return None,
            };
            let count = e.count as usize;
            if count > MAX_STRIPS {
                return None;
            }
            let len = count.checked_mul(width)?;
            let start = if len <= 4 { e.at + 8 } else { order.u32(bytes.get(e.at + 8..e.at + 12)?) as usize };
            let data = bytes.get(start..start.checked_add(len)?)?;
            Some(data.chunks_exact(width).map(|v| if width == 2 { order.u16(v) as u64 } else { order.u32(v) as u64 }).collect())
        };
        let (offsets, counts) = match (values(STRIP_OFFSETS), values(STRIP_BYTE_COUNTS)) {
            (Some(o), Some(c)) => (o, c),
            _ => match (values(TILE_OFFSETS), values(TILE_BYTE_COUNTS)) {
                (Some(o), Some(c)) => (o, c),
                _ => return Ok(None),
            },
        };
        // 範囲が重なっていると 2 回反転して元に戻るので、重なりをまとめてから 1 回ずつ反転する
        let mut ranges: Vec<(usize, usize)> = offsets
            .iter()
            .zip(&counts)
            .map(|(&offset, &count)| {
                let start = (offset as usize).min(bytes.len());
                (start, start.saturating_add(count as usize).min(bytes.len()))
            })
            .filter(|(start, end)| start < end)
            .collect();
        ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
        for (start, end) in ranges {
            match merged.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        for (start, end) in merged {
            bytes[start..end].iter_mut().for_each(|b| *b = b.reverse_bits());
        }
        // FillOrder の値（項目の 8 バイト目からの 2 バイト）を 1 にする
        let one = if order.little { 1u16.to_le_bytes() } else { 1u16.to_be_bytes() };
        bytes[fill.at + 8..fill.at + 10].copy_from_slice(&one);
        Ok(Some(bytes))
    }
}

/// 画像の一部（`x`・`y`・`width`・`height` は画像全体に対する 0〜1 の割合、左上が 0, 0）を
/// 元の解像度で切り出す（長辺が `MAX_EDGE` を超えれば縮小）。戻り値は PNG と説明。
pub(super) fn crop_view(image: &DynamicImage, (x, y, width, height): (f64, f64, f64, f64)) -> Result<(Vec<u8>, String), String> {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return Err("The image has no pixels.".into());
    }
    let left = ((x * w as f64) as u32).min(w - 1);
    let top = ((y * h as f64) as u32).min(h - 1);
    let cw = ((width * w as f64).round() as u32).clamp(1, w - left);
    let ch = ((height * h as f64).round() as u32).clamp(1, h - top);
    let shown = fit(&image.crop_imm(left, top, cw, ch));
    let png = encode_png(&shown)?;
    let (sw, sh) = shown.dimensions();
    Ok((png, format!("Region x={left}..{} y={top}..{} of {w}x{h} pixels (shown at {sw}x{sh}).", left + cw, top + ch)))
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
        assert!(raw.notes.iter().any(|n| n.contains("縮小")));
        assert!(extract(&path, &options(0)).is_err());

        // 右下 25% × 25% を切り出すと、元の解像度（1000 × 750）のまま返る
        let (image, _) = open(&path).unwrap();
        let (png, text) = crop_view(&image, (0.75, 0.75, 0.25, 0.25)).unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().dimensions(), (1000, 750));
        assert!(text.contains("x=3000..4000"));
        // 範囲外はクリップする。大きさ 0 の画像でも止まらない
        assert!(crop_view(&image, (0.9, 0.9, 0.5, 0.5)).is_ok());
        assert!(crop_view(&DynamicImage::new_luma8(0, 0), (0.0, 0.0, 1.0, 1.0)).is_err());
    }

    /// 16 × 2 ピクセルの白黒（1 ビット・非圧縮）の TIFF を作る。`rows` は普通のビット順（左のピクセルが上位ビット、1 が白）。
    fn bilevel_tiff(little: bool, fill_order: u16, rows: [[u8; 2]; 2]) -> Vec<u8> {
        let u16b = |v: u16| if little { v.to_le_bytes() } else { v.to_be_bytes() };
        let u32b = |v: u32| if little { v.to_le_bytes() } else { v.to_be_bytes() };
        let data_at = 8 + 2 + 10 * 12 + 4;
        let mut out = Vec::new();
        out.extend_from_slice(if little { b"II" } else { b"MM" });
        out.extend_from_slice(&u16b(42));
        out.extend_from_slice(&u32b(8));
        out.extend_from_slice(&u16b(10));
        let mut entry = |tag: u16, kind: u16, value: u32| {
            out.extend_from_slice(&u16b(tag));
            out.extend_from_slice(&u16b(kind));
            out.extend_from_slice(&u32b(1));
            if kind == 3 {
                out.extend_from_slice(&u16b(value as u16));
                out.extend_from_slice(&[0, 0]);
            } else {
                out.extend_from_slice(&u32b(value));
            }
        };
        entry(256, 3, 16); // 幅
        entry(257, 3, 2); // 高さ
        entry(258, 3, 1); // 1 ビット
        entry(259, 3, 1); // 非圧縮
        entry(262, 3, 1); // 0 が黒
        entry(266, 3, fill_order as u32);
        entry(273, 4, data_at as u32);
        entry(277, 3, 1);
        entry(278, 3, 2);
        entry(279, 4, 4);
        out.extend_from_slice(&u32b(0));
        assert_eq!(out.len(), data_at);
        for b in rows.iter().flatten() {
            out.push(if fill_order == 2 { b.reverse_bits() } else { *b });
        }
        out
    }

    #[test]
    fn tiff_with_reversed_bit_order_is_read_correctly() {
        let dir = tempfile::tempdir().unwrap();
        // 左端と右端だけ白い行と、左半分が白い行（左右が非対称なので、ビット順を間違えると値が変わる）
        let rows = [[0b1000_0000, 0b0000_0001], [0b1111_1111, 0b0000_0000]];
        let expected = |x: u32, y: u32| -> u8 {
            let (byte, bit) = ((x / 8) as usize, 7 - (x % 8));
            if rows[y as usize][byte] >> bit & 1 == 1 { 255 } else { 0 }
        };
        for little in [true, false] {
            for fill_order in [1, 2] {
                let path = dir.path().join(format!("fill{fill_order}-{little}.tif"));
                std::fs::write(&path, bilevel_tiff(little, fill_order, rows)).unwrap();
                assert_eq!(tiff_fill_order::normalized(&path).unwrap().is_some(), fill_order == 2);
                let (image, format) = open(&path).unwrap();
                assert_eq!(format.as_deref(), Some("TIFF"));
                let gray = image.to_luma8();
                for y in 0..2 {
                    for x in 0..16 {
                        assert_eq!(gray.get_pixel(x, y)[0], expected(x, y), "x={x} y={y} little={little} fill={fill_order}");
                    }
                }
                // 元のファイルは変更しない
                assert_eq!(std::fs::read(&path).unwrap(), bilevel_tiff(little, fill_order, rows));
            }
        }
        // TIFF でないファイル・短すぎるファイルは対象外
        let png = dir.path().join("a.png");
        GrayImage::from_pixel(2, 2, Luma([0])).save(&png).unwrap();
        assert!(tiff_fill_order::normalized(&png).unwrap().is_none());
        let short = dir.path().join("short.tif");
        std::fs::write(&short, b"II*").unwrap();
        assert!(tiff_fill_order::normalized(&short).unwrap().is_none());
    }

    #[test]
    fn broken_tiff_with_reversed_bit_order_does_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        let good = bilevel_tiff(true, 2, [[0x80, 0x01], [0xFF, 0x00]]);
        // 項目 i は 10 + 12 * i バイト目から（6 番目が StripOffsets、9 番目が StripByteCounts）
        let entry = |i: usize| 10 + 12 * i;
        let patched = |at: usize, value: u32| {
            let mut b = good.clone();
            b[at..at + 4].copy_from_slice(&value.to_le_bytes());
            b
        };
        let cases = [
            ("IFD がファイルの外", patched(4, 1_000_000)),
            ("ストリップの数が巨大", patched(entry(9) + 4, u32::MAX)),
            ("ストリップがファイルの外", patched(entry(6) + 8, 1_000_000)),
            ("ストリップの長さが巨大", patched(entry(9) + 8, u32::MAX)),
        ];
        for (name, bytes) in cases {
            let path = dir.path().join("broken.tif");
            std::fs::write(&path, bytes).unwrap();
            // パニックせず、読めるか、エラーを返す
            let _ = tiff_fill_order::normalized(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            let _ = open(&path);
        }
    }
}
