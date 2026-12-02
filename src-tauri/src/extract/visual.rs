//! LLM が MCP のツールで追加の画像を求めたときに、画像を作る元（画像ファイル・PDF）。
//!
//! - 画像ファイル: `view_region` で範囲を元の解像度で切り出す。
//! - PDF: `view_page` でページ全体を画像にし、`view_region` でページの一部を高い解像度で描く
//!   （文字は取れたが名前に必要な情報が足りない場合や、表題欄などの細かい文字を見る場合）。
//!
//! 1 ファイルにつき 1 つ作り、同じファイルの聞き直しでも使い回す（呼び出し回数もファイル単位で数える）。
//! ファイルを読む前に、一覧に追加したときと同じファイルかを確かめる。

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use image::DynamicImage;

use crate::model::{FileEntry, FileKind};

use super::ExtractOptions;

/// 1 ファイルあたりの、画像を見るツール（`view_page`・`view_region`）の呼び出し回数の上限。
pub const MAX_VIEW_CALLS: u32 = 6;

/// ツールが返す画像（PNG）と、その説明（LLM 向け）。
pub struct View {
    pub png: Vec<u8>,
    pub description: String,
}

/// 展開した画像を使い回す分の、アプリ全体での上限（バイト）。超える分は使い回さず、毎回展開する。
const CACHE_LIMIT: u64 = 1 << 30;
static CACHED: AtomicU64 = AtomicU64::new(0);

enum Kind {
    /// 最初に切り出すときに展開し、同じファイルの間は使い回す（全体の上限の範囲で）。
    Image(Mutex<Option<Arc<DynamicImage>>>),
    Pdf { dll: PathBuf },
}

pub struct VisualSource {
    path: PathBuf,
    /// 一覧に追加したときのファイルの実体（取れなかった場合は確かめない）。
    file_key: Option<String>,
    kind: Kind,
    calls: AtomicU32,
    /// 使い回すために持っている画像の大きさ（`CACHED` に数えた分）。
    cached_bytes: AtomicU64,
}

impl Drop for VisualSource {
    fn drop(&mut self) {
        CACHED.fetch_sub(*self.cached_bytes.get_mut(), Ordering::SeqCst);
    }
}

impl std::fmt::Debug for VisualSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VisualSource").field("path", &self.path).field("pdf", &self.is_pdf()).finish()
    }
}

/// 画像を見るツールを使えるファイルなら、その元を返す（画像ファイルと、pdfium.dll がある場合の PDF）。
/// 設定で LLM に画像を渡さない（画像の最大枚数が 0）場合と、ファイルの実体を確かめられない場合は使わない。
pub fn visual_source(file: &FileEntry, options: &ExtractOptions) -> Option<VisualSource> {
    if options.max_images == 0 || (cfg!(windows) && file.file_key.is_none()) {
        return None;
    }
    let kind = match file.kind {
        FileKind::Image => Kind::Image(Mutex::new(None)),
        FileKind::Pdf => Kind::Pdf { dll: super::pdf::locate_dll(options).ok()? },
        _ => return None,
    };
    Some(VisualSource {
        path: PathBuf::from(&file.path),
        file_key: file.file_key.clone(),
        kind,
        calls: AtomicU32::new(0),
        cached_bytes: AtomicU64::new(0),
    })
}

impl VisualSource {
    pub fn is_pdf(&self) -> bool {
        matches!(self.kind, Kind::Pdf { .. })
    }

    /// 呼び出しを 1 回数える。上限に達していれば数えずに false。
    pub fn take_call(&self) -> bool {
        self.calls
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < MAX_VIEW_CALLS).then_some(n + 1))
            .is_ok()
    }

    /// 一覧に追加したときと同じファイルか（途中で別のファイルに置き換わっていたら読まない）。
    fn check_same_file(&self) -> Result<(), String> {
        match &self.file_key {
            Some(expected) if crate::rename::file_key(&self.path).as_deref() != Some(expected.as_str()) => {
                Err("The file was moved or replaced after it was added to the list, so it cannot be shown. Decide the name from what you already have.".into())
            }
            _ => Ok(()),
        }
    }

    /// PDF のページ全体（`page` は 1 始まり）。
    pub fn page(&self, page: u32) -> Result<View, String> {
        let Kind::Pdf { dll } = &self.kind else {
            return Err("view_page is only for PDF files.".into());
        };
        self.check_same_file()?;
        let (png, description) = super::pdf::page_view(dll, &self.path, page)?;
        // 描いている間に置き換わっていたら、その画像は返さない
        self.check_same_file()?;
        Ok(View { png, description })
    }

    /// 範囲（画像・ページ全体に対する 0〜1 の割合、左上が 0, 0）。PDF では `page` が必要。
    pub fn region(&self, page: Option<u32>, rect: (f64, f64, f64, f64)) -> Result<View, String> {
        let (x, y, width, height) = rect;
        let ok = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
        if !(ok(x) && ok(y) && ok(width) && ok(height)) || width <= 0.0 || height <= 0.0 {
            return Err("x, y, width, height must be numbers between 0 and 1 (fractions of the whole image or page; width and height > 0).".into());
        }
        self.check_same_file()?;
        let (png, description) = match &self.kind {
            Kind::Pdf { dll } => {
                let page = page.ok_or("`page` (1-based page number) is required for a PDF.")?;
                super::pdf::region_view(dll, &self.path, page, rect)?
            }
            Kind::Image(cache) => {
                let image = self.image(cache)?;
                super::image::crop_view(&image, rect)?
            }
        };
        self.check_same_file()?;
        Ok(View { png, description })
    }

    /// 展開した画像。全体の上限に収まる間は使い回す。
    fn image(&self, cache: &Mutex<Option<Arc<DynamicImage>>>) -> Result<Arc<DynamicImage>, String> {
        let mut cached = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(image) = cached.as_ref() {
            return Ok(image.clone());
        }
        let image = Arc::new(super::image::open(&self.path)?.0);
        // 展開した後に置き換わっていたら、その画像は使い回さない
        self.check_same_file()?;
        let bytes = image.as_bytes().len() as u64;
        if CACHED.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n + bytes <= CACHE_LIMIT).then_some(n + bytes)).is_ok() {
            self.cached_bytes.fetch_add(bytes, Ordering::SeqCst);
            *cached = Some(image.clone());
        }
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GenericImageView, GrayImage, Luma};
    use std::path::Path;

    fn entry(path: &Path, kind: FileKind) -> FileEntry {
        FileEntry {
            id: "1".into(),
            path: path.to_string_lossy().into_owned(),
            name: "a".into(),
            extension: String::new(),
            kind,
            size: 0,
            modified: None,
            file_key: crate::rename::file_key(path),
        }
    }

    #[test]
    fn image_region_counts_calls_and_checks_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        GrayImage::from_pixel(400, 300, Luma([255])).save(&path).unwrap();
        let options = ExtractOptions { max_chars: 100, max_images: 1, pdfium_dll: None };
        assert!(visual_source(&entry(&path, FileKind::Text), &options).is_none());
        // 設定で画像を渡さない場合は使わない
        let no_images = ExtractOptions { max_chars: 100, max_images: 0, pdfium_dll: None };
        assert!(visual_source(&entry(&path, FileKind::Image), &no_images).is_none());
        let source = visual_source(&entry(&path, FileKind::Image), &options).unwrap();
        assert!(!source.is_pdf());
        assert!(source.page(1).is_err());
        let view = source.region(None, (0.5, 0.5, 0.5, 0.5)).unwrap();
        assert_eq!(image::load_from_memory(&view.png).unwrap().dimensions(), (200, 150));
        assert!(source.region(None, (-0.1, 0.0, 0.5, 0.5)).is_err());
        assert!(source.region(None, (0.0, 0.0, 0.0, 0.5)).is_err());
        for _ in 0..MAX_VIEW_CALLS {
            assert!(source.take_call());
        }
        assert!(!source.take_call());

        // 一覧に追加した後で別のファイルに置き換わったら読まない（Windows だけ実体を照合できる）
        if cfg!(windows) {
            let fresh = visual_source(&entry(&path, FileKind::Image), &options).unwrap();
            std::fs::remove_file(&path).unwrap();
            GrayImage::from_pixel(10, 10, Luma([0])).save(&path).unwrap();
            assert!(fresh.region(None, (0.0, 0.0, 1.0, 1.0)).is_err());
        }
    }
}
