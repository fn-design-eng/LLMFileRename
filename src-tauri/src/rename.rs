//! リネームの実行・履歴・元に戻す。
//!
//! 同じ一括処理の中で名前を入れ替える場合（a→b, b→a）や、大文字・小文字だけの変更にも
//! 対応するため、いったん一時名に変えてから新しい名前に変える 2 段階で行う。

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use crate::model::{RenameBatch, RenameOutcome, RenameRequest, RenamedPair};

const HISTORY_LIMIT: usize = 100;

/// 新しい名前として使えるか（フォルダ区切りなどを含まないか）。
fn validate_new_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("新しい名前が空です。".into());
    }
    if trimmed != name {
        return Err("名前の先頭・末尾に空白があります。".into());
    }
    if name.ends_with('.') {
        return Err("名前の末尾にドットは使えません。".into());
    }
    if let Some(c) = name
        .chars()
        .find(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
    {
        return Err(format!("名前に使えない文字「{c}」があります。"));
    }
    Ok(())
}

/// `dir` の中で使われていない名前を返す。`taken` は同じ一括処理で既に決めたパス（小文字）。
/// フォルダが違えば同じ名前でもよい。
fn unique_target(dir: &Path, name: &str, taken: &HashSet<String>) -> PathBuf {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let mut candidate = name.to_owned();
    let mut n = 2;
    loop {
        let path = dir.join(&candidate);
        if !path.exists() && !taken.contains(&path_key(&path)) {
            return path;
        }
        candidate = format!("{stem}_{n}{ext}");
        n += 1;
    }
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// 名前を変える。変更先に既にファイルがあれば上書きせずに失敗する（Windows 以外用。
/// Windows では `move_verified` がハンドルから直接、上書きせずに名前を変える）。
#[cfg(not(windows))]
fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "exists"));
    }
    fs::rename(from, to)
}

/// ファイルの実体を表す値（ボリューム番号とファイル番号）。名前を変えても、中身を編集しても変わらない。
/// 一覧に追加したファイルと、リネーム・取り消しのときのファイルが同じものかを確かめるのに使う。
/// リンク（シンボリックリンクなど）は、リンクの先ではなくリンクそのものの値になる。
#[cfg(windows)]
pub fn file_key(path: &Path) -> Option<String> {
    use std::os::windows::fs::OpenOptionsExt;
    // ほかのアプリが開いていても読めるよう、すべて共有して開く。リンクの先はたどらない。
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    handle_info(&file).map(|(key, _)| key)
}

#[cfg(windows)]
const FILE_READ_ATTRIBUTES: u32 = 0x80;
#[cfg(windows)]
const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4; // 読み取り・書き込み・削除
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// 開いたファイルの実体を表す値と、属性。
#[cfg(windows)]
fn handle_info(file: &fs::File) -> Option<(String, u32)> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    #[derive(Default)]
    struct ByHandleFileInformation {
        attributes: u32,
        creation_time: [u32; 2],
        last_access_time: [u32; 2],
        last_write_time: [u32; 2],
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(file: *mut std::ffi::c_void, info: *mut ByHandleFileInformation) -> i32;
    }
    let mut info = ByHandleFileInformation::default();
    // SAFETY: 有効なハンドルと、関数が書き込む大きさの構造体を渡す。
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0;
    ok.then(|| {
        (
            format!("{:08x}-{:08x}{:08x}", info.volume_serial_number, info.file_index_high, info.file_index_low),
            info.attributes,
        )
    })
}

#[cfg(not(windows))]
pub fn file_key(_path: &Path) -> Option<String> {
    None
}

/// 実体を照合したうえでの名前の変更の失敗。
#[derive(Debug)]
enum MoveError {
    /// 記録した実体と、今そのパスにあるファイルが違う。
    Replaced,
    /// リンク（シンボリックリンクなど）。リンク先の本物を動かさないよう、名前を変えない。
    Link,
    Io(std::io::Error),
}

impl MoveError {
    fn message(&self, replaced: &str) -> String {
        match self {
            MoveError::Replaced => replaced.to_owned(),
            MoveError::Link => "リンク（シンボリックリンクなど）のため、名前を変えません。".into(),
            MoveError::Io(error) => describe_io_error(error),
        }
    }
}

/// `from` を開き、そのファイルが記録した実体（`expected`）と同じことを確かめてから、
/// 同じハンドルのまま `to` に名前を変える（上書きしない）。確かめてから変えるまでの間に
/// 別のファイルに置き換えられても、そのファイルの名前は変えない。
/// `expected` が無い（記録がない古い履歴）場合は実体を確かめない。どちらの場合もリンクは変えない。
#[cfg(windows)]
fn move_verified(from: &Path, to: &Path, expected: Option<&str>) -> Result<(), MoveError> {
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileInformationByHandle(file: *mut std::ffi::c_void, class: i32, info: *const u8, size: u32) -> i32;
    }
    const DELETE: u32 = 0x0001_0000;
    const FILE_RENAME_INFO: i32 = 3;
    // リンクの先はたどらずに開く（リンクなら、リンクそのものが開く）。
    let file = fs::OpenOptions::new()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(from)
        .map_err(MoveError::Io)?;
    let (key, attributes) = handle_info(&file).ok_or_else(|| MoveError::Io(std::io::Error::last_os_error()))?;
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(MoveError::Link);
    }
    if expected.is_some_and(|expected| key != expected) {
        return Err(MoveError::Replaced);
    }
    // FILE_RENAME_INFO: { ReplaceIfExists(4 バイト), RootDirectory(ポインター), FileNameLength(4), FileName[] }
    let name: Vec<u16> = to.as_os_str().encode_wide().collect();
    let name_offset = 2 * std::mem::size_of::<usize>() + 4;
    let size = name_offset + (name.len() + 1) * 2;
    let mut buffer = vec![0u64; size.div_ceil(8)];
    // SAFETY: buffer は size バイト以上で 8 バイト境界。各項目を構造体の位置に書き込む。
    unsafe {
        let base = buffer.as_mut_ptr().cast::<u8>();
        // ReplaceIfExists = 0（上書きしない）・RootDirectory = NULL は 0 のまま
        base.add(2 * std::mem::size_of::<usize>()).cast::<u32>().write((name.len() * 2) as u32);
        std::ptr::copy_nonoverlapping(name.as_ptr(), base.add(name_offset).cast::<u16>(), name.len());
    }
    // SAFETY: 有効なハンドルと、上で組み立てた FILE_RENAME_INFO を渡す。
    let ok = unsafe {
        SetFileInformationByHandle(file.as_raw_handle(), FILE_RENAME_INFO, buffer.as_ptr().cast(), size as u32)
    } != 0;
    if ok {
        Ok(())
    } else {
        Err(MoveError::Io(std::io::Error::last_os_error()))
    }
}

#[cfg(not(windows))]
fn move_verified(from: &Path, to: &Path, expected: Option<&str>) -> Result<(), MoveError> {
    if fs::symlink_metadata(from).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(MoveError::Link);
    }
    if expected.is_some_and(|expected| file_key(from).as_deref() != Some(expected)) {
        return Err(MoveError::Replaced);
    }
    rename_no_replace(from, to).map_err(MoveError::Io)
}

struct Staged {
    file_id: String,
    from: PathBuf,
    temp: PathBuf,
    new_name: String,
    file_key: Option<String>,
}

fn temp_path(dir: &Path) -> PathBuf {
    dir.join(format!(".llmfr-{}.tmp", uuid::Uuid::new_v4().simple()))
}

/// 一時名から元の名前に戻す（上書きしない・実体を確かめる）。戻せなければ、一時名の場所を含めた説明と true を返す。
fn restore(temp: &Path, original: &Path, key: Option<&str>, error: String) -> (String, bool) {
    match move_verified(temp, original, key) {
        Ok(()) => (error, false),
        Err(_) => (format!("{error}。ファイルは一時的な名前 {} のままです。", temp.display()), true),
    }
}

/// 承認されたリネームを実行する。成功したものだけ履歴（RenameBatch）に入れる。
pub fn execute(requests: &[RenameRequest], preset_name: &str) -> (Option<RenameBatch>, Vec<RenameOutcome>) {
    let mut outcomes = Vec::new();
    let mut staged = Vec::new();

    // 1 段階目: 一時名へ。
    for request in requests {
        let from = PathBuf::from(&request.path);
        let fail = |message: String| RenameOutcome {
            file_id: request.file_id.clone(),
            from: request.path.clone(),
            to: None,
            error: Some(message),
        };
        if let Err(message) = validate_new_name(&request.new_name) {
            outcomes.push(fail(message));
            continue;
        }
        if from.file_name().and_then(|n| n.to_str()) == Some(request.new_name.as_str()) {
            outcomes.push(fail("名前が変わっていません。".into()));
            continue;
        }
        if !from.is_file() {
            outcomes.push(fail("元のファイルが見つかりません（移動・削除された可能性があります）。".into()));
            continue;
        }
        // 一覧に追加したときに実体を記録できなかったファイルは、同じものか確かめられないので変えない。
        if cfg!(windows) && request.file_key.is_none() {
            outcomes.push(fail(
                "一覧に追加したときにファイルの実体を確認できませんでした。一覧に追加し直してください。".into(),
            ));
            continue;
        }
        let Some(dir) = from.parent() else {
            outcomes.push(fail("フォルダを特定できません。".into()));
            continue;
        };
        let temp = temp_path(dir);
        match move_verified(&from, &temp, request.file_key.as_deref()) {
            Ok(()) => staged.push(Staged {
                file_id: request.file_id.clone(),
                from,
                temp,
                new_name: request.new_name.clone(),
                file_key: request.file_key.clone(),
            }),
            Err(error) => outcomes.push(fail(
                error.message("一覧に追加したときとは別のファイルに置き換わっています。一覧に追加し直してください。"),
            )),
        }
    }

    // 2 段階目: 新しい名前へ（重複は _2, _3 … を付ける）。重複は同じフォルダの中だけで数える。
    let mut taken: HashSet<String> = HashSet::new();
    let mut pairs = Vec::new();
    for item in staged {
        let dir = item.temp.parent().expect("一時名はフォルダ内にある").to_path_buf();
        let from_text = item.from.to_string_lossy().into_owned();
        // 確かめてから変えるまでの間に同じ名前のファイルができた場合に備え、数回やり直す。
        // 一時名のファイルも、実体を確かめてから変える（一時名の間に置き換えられても、そのファイルは動かさない）。
        let key = item.file_key.as_deref();
        let mut target = unique_target(&dir, &item.new_name, &taken);
        let mut result = move_verified(&item.temp, &target, key);
        for _ in 0..4 {
            if !matches!(result, Err(MoveError::Io(_))) || !target.exists() {
                break;
            }
            target = unique_target(&dir, &item.new_name, &taken);
            result = move_verified(&item.temp, &target, key);
        }
        match result {
            Ok(()) => {
                taken.insert(path_key(&target));
                let to_text = target.to_string_lossy().into_owned();
                let key = item.file_key.clone().or_else(|| file_key(&target));
                pairs.push(RenamedPair { from: from_text.clone(), to: to_text.clone(), file_key: key, listed: None });
                outcomes.push(RenameOutcome {
                    file_id: item.file_id,
                    from: from_text,
                    to: Some(to_text),
                    error: None,
                });
            }
            Err(error) => {
                let message = error.message("一時名のファイルが別のファイルに置き換わっています");
                let (message, _) = restore(&item.temp, &item.from, key, message);
                outcomes.push(RenameOutcome {
                    file_id: item.file_id,
                    from: from_text,
                    to: None,
                    error: Some(message),
                });
            }
        }
    }

    let batch = (!pairs.is_empty()).then(|| RenameBatch {
        id: uuid::Uuid::new_v4().to_string(),
        executed_at: chrono::Local::now().to_rfc3339(),
        preset_name: preset_name.to_owned(),
        entries: pairs,
        undone: false,
    });
    (batch, outcomes)
}

/// 元に戻した結果。
pub struct UndoReport {
    /// 戻せたものと戻せなかったもの（`from` は戻す前のパス）。
    pub outcomes: Vec<RenameOutcome>,
    /// 戻せず、一時名のまま残ったもの（履歴の `to`, 今の一時名のパス）。
    /// 履歴の `to` を一時名に書き換えておけば、原因を解消してから再び戻せる。
    pub moved: Vec<(String, String)>,
    /// 戻せたもの（履歴の `to`）。履歴から外す。
    pub restored: Vec<String>,
}

/// 一括処理を元に戻す。
pub fn undo(batch: &RenameBatch) -> UndoReport {
    // `from` は一覧に出ているパス（一時名に書き換えた履歴では、元のリネーム後のパス）。
    let outcome = |pair: &RenamedPair, error: Option<String>| RenameOutcome {
        file_id: String::new(),
        from: pair.listed.clone().unwrap_or_else(|| pair.to.clone()),
        to: error.is_none().then(|| pair.from.clone()),
        error,
    };
    let mut outcomes = Vec::new();
    let mut moved = Vec::new();
    let mut restored = Vec::new();
    // 1 段階目: 現在の名前 → 一時名。
    let mut staged = Vec::new();
    for pair in &batch.entries {
        let current = Path::new(&pair.to);
        if !current.is_file() {
            outcomes.push(outcome(
                pair,
                Some("リネーム後のファイルが見つかりません（移動・削除された可能性があります）。".into()),
            ));
            continue;
        }
        let temp = temp_path(current.parent().unwrap_or(Path::new(".")));
        match move_verified(current, &temp, pair.file_key.as_deref()) {
            Ok(()) => staged.push((pair, temp)),
            Err(error) => {
                outcomes.push(outcome(pair, Some(error.message("リネーム後の名前の場所に、別のファイルが置かれています。"))))
            }
        }
    }
    // 2 段階目: 一時名 → 元の名前。元の名前が使われていれば戻さない（上書きしない）。
    for (pair, temp) in staged {
        let original = Path::new(&pair.from);
        let error = match move_verified(&temp, original, pair.file_key.as_deref()) {
            Ok(()) => {
                restored.push(pair.to.clone());
                None
            }
            Err(e) => {
                let message = if original.exists() {
                    "元の名前のファイルが既にあります".to_owned()
                } else {
                    e.message("一時名のファイルが別のファイルに置き換わっています")
                };
                let (message, stuck) = restore(&temp, Path::new(&pair.to), pair.file_key.as_deref(), message);
                if stuck {
                    moved.push((pair.to.clone(), temp.to_string_lossy().into_owned()));
                }
                Some(message)
            }
        };
        outcomes.push(outcome(pair, error));
    }
    UndoReport { outcomes, moved, restored }
}

fn describe_io_error(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => {
            "アクセスが拒否されました（ファイルが開かれているか、権限がありません）".into()
        }
        std::io::ErrorKind::NotFound => "ファイルが見つかりません".into(),
        std::io::ErrorKind::AlreadyExists => "同じ名前のファイルが既にあります".into(),
        _ => format!("リネームできませんでした: {error}"),
    }
}

// ---------------------------------------------------------------------------
// 履歴の保存
// ---------------------------------------------------------------------------

pub fn load_history(path: &Path) -> Vec<RenameBatch> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// 新しい一括処理を先頭に追加して保存する。
pub fn push_history(path: &Path, batch: RenameBatch) -> Result<(), String> {
    let mut history = load_history(path);
    history.insert(0, batch);
    history.truncate(HISTORY_LIMIT);
    crate::settings::write_json(path, &history)
}

/// 元に戻せたもの（`restored` は戻す前のパス＝`RenamedPair::to`）を履歴から外す。
/// すべて戻せたら取り消し済みにする。戻せなかったものは、あとで同じ履歴から再び戻せる
/// （一時名のまま残ったもの `moved` は、履歴の `to` を一時名に書き換える）。
pub fn record_undo(path: &Path, id: &str, restored: &[String], moved: &[(String, String)]) -> Result<(), String> {
    let mut history = load_history(path);
    if let Some(batch) = history.iter_mut().find(|b| b.id == id) {
        if batch.entries.iter().all(|pair| restored.contains(&pair.to)) {
            // すべて戻せた処理は、内訳を残したまま「元に戻し済み」にする（履歴で何を戻したか見られるように）。
            batch.undone = true;
            return crate::settings::write_json(path, &history);
        }
        // 一部だけ戻せた場合は、戻せたものを外す（残りは原因を解消してから再び戻せる）。
        batch.entries.retain(|pair| !restored.contains(&pair.to));
        for pair in &mut batch.entries {
            if let Some((_, temp)) = moved.iter().find(|(to, _)| *to == pair.to) {
                // 一覧に出ているパスは最初のリネーム後のパスのまま覚えておく
                if pair.listed.is_none() {
                    pair.listed = Some(pair.to.clone());
                }
                pair.to = temp.clone();
            }
        }
        if batch.entries.is_empty() {
            batch.undone = true;
        }
    }
    crate::settings::write_json(path, &history)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(dir: &Path, from: &str, to: &str) -> RenameRequest {
        RenameRequest {
            file_id: from.into(),
            path: dir.join(from).to_string_lossy().into_owned(),
            new_name: to.into(),
            file_key: file_key(&dir.join(from)),
        }
    }

    #[test]
    fn never_overwrites_and_checks_identity() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "A").unwrap();
        fs::write(dir.path().join("b.txt"), "B").unwrap();
        // 上書きしない名前の変更
        assert!(move_verified(&dir.path().join("a.txt"), &dir.path().join("b.txt"), None).is_err());
        assert_eq!(fs::read_to_string(dir.path().join("b.txt")).unwrap(), "B");

        // 一覧に追加した後で、同じ名前の別のファイルに置き換わった
        let req = request(dir.path(), "a.txt", "c.txt");
        fs::remove_file(dir.path().join("a.txt")).unwrap();
        fs::write(dir.path().join("a.txt"), "別").unwrap();
        let (batch, outcomes) = execute(&[req], "テスト");
        assert!(batch.is_none() && outcomes[0].error.is_some(), "{outcomes:?}");
        assert!(dir.path().join("a.txt").is_file());

        // 取り消し: リネーム後の場所に別のファイルが置かれていたら戻さない
        let (batch, _) = execute(&[request(dir.path(), "a.txt", "c.txt")], "テスト");
        let batch = batch.unwrap();
        fs::remove_file(dir.path().join("c.txt")).unwrap();
        fs::write(dir.path().join("c.txt"), "置き換え").unwrap();
        let undone = undo(&batch).outcomes;
        assert!(undone[0].error.is_some());
        assert_eq!(fs::read_to_string(dir.path().join("c.txt")).unwrap(), "置き換え");
    }

    #[test]
    fn same_name_in_other_folders_is_not_numbered_and_partial_undo_can_retry() {
        let root = tempfile::tempdir().unwrap();
        let (d1, d2) = (root.path().join("1"), root.path().join("2"));
        fs::create_dir_all(&d1).unwrap();
        fs::create_dir_all(&d2).unwrap();
        fs::write(d1.join("x.pdf"), "1").unwrap();
        fs::write(d2.join("y.pdf"), "2").unwrap();
        let (batch, outcomes) = execute(&[request(&d1, "x.pdf", "見積書.pdf"), request(&d2, "y.pdf", "見積書.pdf")], "テスト");
        assert!(outcomes.iter().all(|o| o.to.as_deref().is_some_and(|t| t.ends_with("見積書.pdf"))), "{outcomes:?}");

        // 片方の元の名前が塞がっていると、そちらだけ戻せない。塞いでいたファイルを消せば、残りを戻せる。
        let history = root.path().join("history.json");
        let batch = batch.unwrap();
        push_history(&history, batch.clone()).unwrap();
        fs::write(d2.join("y.pdf"), "塞ぐ").unwrap();
        let first = undo(&batch);
        let restored = first.restored.clone();
        assert_eq!(restored.len(), 1);
        record_undo(&history, &batch.id, &restored, &[]).unwrap();
        let left = load_history(&history).remove(0);
        assert!(!left.undone && left.entries.len() == 1);
        fs::remove_file(d2.join("y.pdf")).unwrap();
        assert!(undo(&left).outcomes.iter().all(|o| o.error.is_none()));
        assert_eq!(fs::read_to_string(d2.join("y.pdf")).unwrap(), "2");
    }

    #[test]
    fn undo_left_at_temporary_name_can_be_retried_from_history() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "A").unwrap();
        let (batch, _) = execute(&[request(dir.path(), "a.txt", "b.txt")], "テスト");
        let batch = batch.unwrap();
        let history = dir.path().join("history.json");
        push_history(&history, batch.clone()).unwrap();
        // 一時名のまま残った（元の名前もリネーム後の名前も塞がっていた）場合を、履歴の書き換えで再現する
        let temp = temp_path(dir.path());
        fs::rename(dir.path().join("b.txt"), &temp).unwrap();
        let to = batch.entries[0].to.clone();
        record_undo(&history, &batch.id, &[], &[(to, temp.to_string_lossy().into_owned())]).unwrap();
        let left = load_history(&history).remove(0);
        assert_eq!(Path::new(&left.entries[0].to), temp.as_path());
        let report = undo(&left);
        assert!(report.outcomes[0].error.is_none(), "{:?}", report.outcomes);
        // 一覧に出ているパス（最初のリネーム後のパス）で結果を返す
        assert_eq!(report.outcomes[0].from, batch.entries[0].to);
        assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "A");
    }

    #[test]
    fn verified_move_renames_only_the_recorded_file() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (dir.path().join("a.txt"), dir.path().join("b.txt"), dir.path().join("c.txt"));
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let key = file_key(&a);
        // 上書きしない
        assert!(matches!(move_verified(&a, &b, key.as_deref()), Err(MoveError::Io(_))));
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
        // 別のファイルの名前は変えない
        if cfg!(windows) {
            assert!(matches!(move_verified(&b, &c, key.as_deref()), Err(MoveError::Replaced)));
            assert!(b.is_file() && !c.exists());
        }
        // 記録した実体なら変える（日本語の名前も）
        let japanese = dir.path().join("見積書.txt");
        move_verified(&a, &japanese, key.as_deref()).unwrap();
        assert_eq!(fs::read_to_string(&japanese).unwrap(), "A");
        assert_eq!(file_key(&japanese), key);
    }

    #[test]
    fn links_are_not_renamed() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("real.pdf"), "本物").unwrap();
        let link = dir.path().join("link.pdf");
        // シンボリックリンクは開発者モードか管理者権限でないと作れないので、作れない環境では確かめない
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink"])
            .arg(&link)
            .arg(other.join("real.pdf"))
            .output()
            .is_ok_and(|o| o.status.success());
        if !made {
            return;
        }
        let (batch, outcomes) = execute(&[request(dir.path(), "link.pdf", "renamed.pdf")], "テスト");
        assert!(batch.is_none() && outcomes[0].error.as_deref().is_some_and(|e| e.contains("リンク")), "{outcomes:?}");
        assert!(other.join("real.pdf").is_file(), "リンク先の本物は動かさない");
    }

    #[test]
    fn renames_swaps_and_undoes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "A").unwrap();
        fs::write(dir.path().join("b.txt"), "B").unwrap();
        let (batch, outcomes) = execute(
            &[request(dir.path(), "a.txt", "b.txt"), request(dir.path(), "b.txt", "a.txt")],
            "テスト",
        );
        assert!(outcomes.iter().all(|o| o.error.is_none()), "{outcomes:?}");
        assert_eq!(fs::read_to_string(dir.path().join("b.txt")).unwrap(), "A");
        assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "B");

        let undone = undo(&batch.unwrap()).outcomes;
        assert!(undone.iter().all(|o| o.error.is_none()), "{undone:?}");
        assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "A");
        assert_eq!(fs::read_to_string(dir.path().join("b.txt")).unwrap(), "B");
    }

    #[test]
    fn avoids_existing_names_and_records_history() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("x.pdf"), "X").unwrap();
        fs::write(dir.path().join("y.pdf"), "Y").unwrap();
        fs::write(dir.path().join("請求書.pdf"), "既存").unwrap();
        let (batch, outcomes) = execute(
            &[request(dir.path(), "x.pdf", "請求書.pdf"), request(dir.path(), "y.pdf", "請求書.pdf")],
            "テスト",
        );
        let to: Vec<_> = outcomes.iter().map(|o| o.to.clone().unwrap()).collect();
        assert!(to[0].ends_with("請求書_2.pdf"));
        assert!(to[1].ends_with("請求書_3.pdf"));

        let history_path = dir.path().join("history.json");
        push_history(&history_path, batch.clone().unwrap()).unwrap();
        let batch = batch.unwrap();
        let report = undo(&batch);
        let undone = report.outcomes;
        assert!(undone.iter().all(|o| o.error.is_none()), "{undone:?}");
        assert!(dir.path().join("x.pdf").is_file() && dir.path().join("y.pdf").is_file());
        let restored = report.restored;
        record_undo(&history_path, &batch.id, &restored, &[]).unwrap();
        // すべて戻せたら、内訳を残したまま元に戻し済みにする
        let done = load_history(&history_path).remove(0);
        assert!(done.undone && done.entries.len() == batch.entries.len());
    }

    #[test]
    fn case_only_rename_and_invalid_names() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("memo.txt"), "m").unwrap();
        let (_, outcomes) = execute(
            &[
                request(dir.path(), "memo.txt", "Memo.txt"),
                request(dir.path(), "none.txt", "a.txt"),
                request(dir.path(), "memo.txt", "a/b.txt"),
            ],
            "テスト",
        );
        assert!(outcomes.iter().any(|o| o.to.as_deref().is_some_and(|t| t.ends_with("Memo.txt"))));
        assert_eq!(outcomes.iter().filter(|o| o.error.is_some()).count(), 2);
    }
}
