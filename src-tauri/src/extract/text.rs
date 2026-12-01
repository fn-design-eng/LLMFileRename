//! テキスト系ファイル。文字コードは BOM → UTF-8 → chardetng の順に判定する。

use std::{fs::File, io::Read, path::Path};

use super::{ExtractOptions, Raw};

/// 読み込む最大バイト数。
const MAX_BYTES: u64 = 4 * 1024 * 1024;

pub(crate) fn extract(path: &Path, _options: &ExtractOptions) -> Result<Raw, String> {
    let file = File::open(path).map_err(|e| format!("ファイルを開けませんでした: {e}"))?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut bytes = Vec::new();
    file.take(MAX_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("ファイルを読み込めませんでした: {e}"))?;
    let mut raw = Raw::default();
    let (text, name) = decode(&bytes, len > MAX_BYTES);
    raw.text = text;
    if len > MAX_BYTES {
        raw.cut = true;
        raw.notes.push("ファイルが大きいため、先頭部分だけを読み取りました。".into());
    }
    if name != "UTF-8" {
        raw.notes.push(format!("文字コードを {name} と判定して読み取りました。"));
    }
    Ok(raw)
}

/// バイト列を文字列にする。戻り値は（本文, 文字コード名）。
/// `partial` は末尾が途中で切れている可能性があること。
pub(crate) fn decode(bytes: &[u8], partial: bool) -> (String, &'static str) {
    if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        let (s, _) = enc.decode_without_bom_handling(&bytes[bom_len..]);
        return (s.into_owned(), enc.name());
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => return (s.to_string(), "UTF-8"),
        Err(e) => {
            // 読み込みの打ち切りで最後の 1 文字だけ欠けた場合は UTF-8 とみなす。
            if partial && e.error_len().is_none() {
                let valid = &bytes[..e.valid_up_to()];
                return (String::from_utf8_lossy(valid).into_owned(), "UTF-8");
            }
        }
    }
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, !partial);
    let enc = detector.guess(None, true);
    let (s, _) = enc.decode_without_bom_handling(bytes);
    (s.into_owned(), enc.name())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::extract as extract_any;
    use crate::model::FileKind;

    fn options() -> ExtractOptions {
        ExtractOptions { max_chars: 1000, max_images: 0, pdfium_dll: None }
    }

    #[test]
    fn reads_shift_jis() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        let (bytes, _, _) = encoding_rs::SHIFT_JIS
            .encode("請求書\n株式会社テスト御中 合計金額 123,456円\n見積番号 2024-001 をご確認ください。");
        std::fs::write(&path, &bytes).unwrap();
        let out = extract_any(&path, FileKind::Text, &options()).unwrap();
        assert!(out.text.contains("請求書"), "{}", out.text);
        assert!(out.text.contains("株式会社テスト"));
        assert!(out.notes.iter().any(|n| n.contains("文字コード")));
    }

    #[test]
    fn reads_utf8_and_utf16_bom() {
        let dir = tempfile::tempdir().unwrap();
        let p1 = dir.path().join("u8.txt");
        std::fs::write(&p1, "\u{feff}こんにちは".as_bytes()).unwrap();
        assert_eq!(extract_any(&p1, FileKind::Text, &options()).unwrap().text, "こんにちは");
        let p2 = dir.path().join("u16.txt");
        let mut b = vec![0xff, 0xfe];
        for u in "議事録".encode_utf16() {
            b.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(&p2, b).unwrap();
        assert_eq!(extract_any(&p2, FileKind::Text, &options()).unwrap().text, "議事録");
    }

    #[test]
    fn truncates_long_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.txt");
        std::fs::write(&path, "あ".repeat(5000)).unwrap();
        let out = extract_any(&path, FileKind::Text, &ExtractOptions { max_chars: 100, ..options() }).unwrap();
        assert_eq!(out.text.chars().count(), 100);
        assert!(out.truncated);
    }
}
