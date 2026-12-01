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

/// `dir` の中で使われていない名前を返す。`taken` は同じ一括処理で既に決めた名前（小文字）。
fn unique_target(dir: &Path, name: &str, taken: &HashSet<String>) -> PathBuf {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let mut candidate = name.to_owned();
    let mut n = 2;
    loop {
        let path = dir.join(&candidate);
        if !path.exists() && !taken.contains(&candidate.to_lowercase()) {
            return path;
        }
        candidate = format!("{stem}_{n}{ext}");
        n += 1;
    }
}

struct Staged {
    file_id: String,
    from: PathBuf,
    temp: PathBuf,
    new_name: String,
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
        let Some(dir) = from.parent() else {
            outcomes.push(fail("フォルダを特定できません。".into()));
            continue;
        };
        let temp = dir.join(format!(".llmfr-{}.tmp", uuid::Uuid::new_v4().simple()));
        match fs::rename(&from, &temp) {
            Ok(()) => staged.push(Staged {
                file_id: request.file_id.clone(),
                from,
                temp,
                new_name: request.new_name.clone(),
            }),
            Err(error) => outcomes.push(fail(describe_io_error(&error))),
        }
    }

    // 2 段階目: 新しい名前へ（重複は _2, _3 … を付ける）。
    let mut taken: HashSet<String> = HashSet::new();
    let mut pairs = Vec::new();
    for item in staged {
        let dir = item.temp.parent().expect("一時名はフォルダ内にある").to_path_buf();
        let target = unique_target(&dir, &item.new_name, &taken);
        let from_text = item.from.to_string_lossy().into_owned();
        match fs::rename(&item.temp, &target) {
            Ok(()) => {
                if let Some(name) = target.file_name().and_then(|n| n.to_str()) {
                    taken.insert(name.to_lowercase());
                }
                let to_text = target.to_string_lossy().into_owned();
                pairs.push(RenamedPair { from: from_text.clone(), to: to_text.clone() });
                outcomes.push(RenameOutcome {
                    file_id: item.file_id,
                    from: from_text,
                    to: Some(to_text),
                    error: None,
                });
            }
            Err(error) => {
                // 元の名前に戻す。戻せなければ一時名の場所を伝える。
                let message = match fs::rename(&item.temp, &item.from) {
                    Ok(()) => describe_io_error(&error),
                    Err(_) => format!(
                        "{}。ファイルは一時的な名前 {} のままです。",
                        describe_io_error(&error),
                        item.temp.display()
                    ),
                };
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

/// 一括処理を元に戻す。戻せたものと戻せなかったものを返す。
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
        let temp = current
            .with_file_name(format!(".llmfr-{}.tmp", uuid::Uuid::new_v4().simple()));
        match fs::rename(current, &temp) {
            Ok(()) => staged.push((pair, temp)),
            Err(error) => outcomes.push(outcome(pair, Some(describe_io_error(&error)))),
        }
    }
    // 2 段階目: 一時名 → 元の名前。元の名前が使われていれば戻さない。
    for (pair, temp) in staged {
        let original = Path::new(&pair.from);
        let error = if original.exists() {
            Some("元の名前のファイルが既にあります。".to_owned())
        } else {
            fs::rename(&temp, original).err().map(|e| describe_io_error(&e))
        };
        if error.is_some() {
            let _ = fs::rename(&temp, &pair.to);
        }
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

pub fn mark_undone(path: &Path, id: &str) -> Result<(), String> {
    let mut history = load_history(path);
    if let Some(batch) = history.iter_mut().find(|b| b.id == id) {
        batch.undone = true;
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
        }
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
        mark_undone(&history_path, &batch.id).unwrap();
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
