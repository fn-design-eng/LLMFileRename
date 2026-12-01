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

/// 名前を変える。変更先に既にファイルがあれば上書きせずに失敗する
/// （`fs::rename` は Windows でも既存のファイルを置き換えてしまうため使わない）。
#[cfg(windows)]
pub fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let wide = |p: &Path| p.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let (from, to) = (wide(from), wide(to));
    // flags = 0: MOVEFILE_REPLACE_EXISTING を付けない（同じボリューム内の名前の変更だけ）。
    // SAFETY: どちらも NUL 終端の UTF-16 文字列で、呼び出しの間は有効。
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
pub fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "exists"));
    }
    fs::rename(from, to)
}

/// ファイルの実体を表す値（ボリューム番号とファイル番号）。名前を変えても、中身を編集しても変わらない。
/// 一覧に追加したファイルと、リネーム・取り消しのときのファイルが同じものかを確かめるのに使う。
#[cfg(windows)]
pub fn file_key(path: &Path) -> Option<String> {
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
    // std は読み取り・書き込み・削除の共有を許して開くので、ほかのアプリが開いていても読める。
    let file = fs::File::open(path).ok()?;
    let mut info = ByHandleFileInformation::default();
    // SAFETY: 有効なハンドルと、関数が書き込む大きさの構造体を渡す。
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0;
    ok.then(|| format!("{:08x}-{:08x}{:08x}", info.volume_serial_number, info.file_index_high, info.file_index_low))
}

#[cfg(not(windows))]
pub fn file_key(_path: &Path) -> Option<String> {
    None
}

/// 記録した実体と、今そのパスにあるファイルが同じか（記録がない古い履歴は確かめない）。
fn same_file(path: &Path, expected: Option<&str>) -> bool {
    match expected {
        None => true,
        Some(expected) => file_key(path).as_deref() == Some(expected),
    }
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

/// 一時名から元の名前に戻す（上書きしない）。戻せなければ、一時名の場所を含めた説明を返す。
fn restore(temp: &Path, original: &Path, error: String) -> String {
    match rename_no_replace(temp, original) {
        Ok(()) => error,
        Err(_) => format!("{error}。ファイルは一時的な名前 {} のままです。", temp.display()),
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
        if !same_file(&from, request.file_key.as_deref()) {
            outcomes.push(fail(
                "一覧に追加したときとは別のファイルに置き換わっています。一覧に追加し直してください。".into(),
            ));
            continue;
        }
        let Some(dir) = from.parent() else {
            outcomes.push(fail("フォルダを特定できません。".into()));
            continue;
        };
        let temp = temp_path(dir);
        match rename_no_replace(&from, &temp) {
            Ok(()) => staged.push(Staged {
                file_id: request.file_id.clone(),
                from,
                temp,
                new_name: request.new_name.clone(),
                file_key: request.file_key.clone(),
            }),
            Err(error) => outcomes.push(fail(describe_io_error(&error))),
        }
    }

    // 2 段階目: 新しい名前へ（重複は _2, _3 … を付ける）。重複は同じフォルダの中だけで数える。
    let mut taken: HashSet<String> = HashSet::new();
    let mut pairs = Vec::new();
    for item in staged {
        let dir = item.temp.parent().expect("一時名はフォルダ内にある").to_path_buf();
        let from_text = item.from.to_string_lossy().into_owned();
        // 確かめてから変えるまでの間に同じ名前のファイルができた場合に備え、数回やり直す。
        let mut target = unique_target(&dir, &item.new_name, &taken);
        let mut result = rename_no_replace(&item.temp, &target);
        for _ in 0..4 {
            if result.is_ok() || !target.exists() {
                break;
            }
            target = unique_target(&dir, &item.new_name, &taken);
            result = rename_no_replace(&item.temp, &target);
        }
        match result {
            Ok(()) => {
                taken.insert(path_key(&target));
                let to_text = target.to_string_lossy().into_owned();
                let key = item.file_key.clone().or_else(|| file_key(&target));
                pairs.push(RenamedPair { from: from_text.clone(), to: to_text.clone(), file_key: key });
                outcomes.push(RenameOutcome {
                    file_id: item.file_id,
                    from: from_text,
                    to: Some(to_text),
                    error: None,
                });
            }
            Err(error) => {
                let message = restore(&item.temp, &item.from, describe_io_error(&error));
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

/// 一括処理を元に戻す。戻せたものと戻せなかったものを返す（`from` は戻す前のパス）。
pub fn undo(batch: &RenameBatch) -> Vec<RenameOutcome> {
    let outcome = |pair: &RenamedPair, error: Option<String>| RenameOutcome {
        file_id: String::new(),
        from: pair.to.clone(),
        to: error.is_none().then(|| pair.from.clone()),
        error,
    };
    let mut outcomes = Vec::new();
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
        if !same_file(current, pair.file_key.as_deref()) {
            outcomes.push(outcome(pair, Some("リネーム後の名前の場所に、別のファイルが置かれています。".into())));
            continue;
        }
        let temp = temp_path(current.parent().unwrap_or(Path::new(".")));
        match rename_no_replace(current, &temp) {
            Ok(()) => staged.push((pair, temp)),
            Err(error) => outcomes.push(outcome(pair, Some(describe_io_error(&error)))),
        }
    }
    // 2 段階目: 一時名 → 元の名前。元の名前が使われていれば戻さない（上書きしない）。
    for (pair, temp) in staged {
        let original = Path::new(&pair.from);
        let error = match rename_no_replace(&temp, original) {
            Ok(()) => None,
            Err(e) => {
                let message = if original.exists() {
                    "元の名前のファイルが既にあります".to_owned()
                } else {
                    describe_io_error(&e)
                };
                Some(restore(&temp, Path::new(&pair.to), message))
            }
        };
        outcomes.push(outcome(pair, error));
    }
    outcomes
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
/// すべて戻せたら取り消し済みにする。戻せなかったものは、あとで同じ履歴から再び戻せる。
pub fn record_undo(path: &Path, id: &str, restored: &[String]) -> Result<(), String> {
    let mut history = load_history(path);
    if let Some(batch) = history.iter_mut().find(|b| b.id == id) {
        batch.entries.retain(|pair| !restored.contains(&pair.to));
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
        assert!(rename_no_replace(&dir.path().join("a.txt"), &dir.path().join("b.txt")).is_err());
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
        let undone = undo(&batch);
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
        let restored: Vec<String> = first.iter().filter(|o| o.error.is_none()).map(|o| o.from.clone()).collect();
        assert_eq!(restored.len(), 1);
        record_undo(&history, &batch.id, &restored).unwrap();
        let left = load_history(&history).remove(0);
        assert!(!left.undone && left.entries.len() == 1);
        fs::remove_file(d2.join("y.pdf")).unwrap();
        assert!(undo(&left).iter().all(|o| o.error.is_none()));
        assert_eq!(fs::read_to_string(d2.join("y.pdf")).unwrap(), "2");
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

        let undone = undo(&batch.unwrap());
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
        let undone = undo(&batch);
        assert!(undone.iter().all(|o| o.error.is_none()), "{undone:?}");
        assert!(dir.path().join("x.pdf").is_file() && dir.path().join("y.pdf").is_file());
        let restored: Vec<String> = undone.iter().map(|o| o.from.clone()).collect();
        record_undo(&history_path, &batch.id, &restored).unwrap();
        assert!(load_history(&history_path)[0].undone);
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
