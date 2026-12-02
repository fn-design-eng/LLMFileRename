//! アプリ専用の CODEX_HOME と、通常の Codex とのログイン情報（auth.json）の同期。
//!
//! 専用フォルダーを使うことで、ユーザーの MCP サーバー・プラグイン・AGENTS.md を読み込ませない。
//! ChatGPT のリフレッシュトークンは更新のたびに替わるため、専用側で更新されたら通常側へ書き戻し、
//! 通常の Codex がログアウトされないようにする。トークンの中身はログ・エラーに出さない。

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde_json::{json, Value};

const AUTH: &str = "auth.json";
const RECORD: &str = "llmfr-sync.json";

/// Codex の会話の記録（命名に使った本文・画像の写しを含む）。使い終わったら消す。
/// 消すのはこれらの既知の名前だけにする（知らないファイル・フォルダーには触らない）。
const RECORD_DIRS: &[&str] =
    &["sessions", "archived_sessions", "log", "logs", "tmp", ".tmp", "shell_snapshots", "thread-writer-locks", "memories"];
const RECORD_FILES: &[&str] = &["session_index.jsonl", "session_index.jsonl.lock", "history.jsonl"];

fn is_record(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    RECORD_DIRS.contains(&lower.as_str()) || RECORD_FILES.contains(&lower.as_str()) || lower.contains(".sqlite")
}

/// ほかのアプリのプロセスが専用フォルダーを使っている印（開いている間は消せない）。
const IN_USE_PREFIX: &str = "llmfr-in-use-";
static IN_USE: Mutex<Option<(PathBuf, std::fs::File)>> = Mutex::new(None);

/// リンク（シンボリックリンク・ジャンクションなど、再解析ポイント）か。調べられなければリンクとみなす。
fn is_link(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        #[cfg(windows)]
        Ok(meta) => {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 0x400 != 0 || meta.file_type().is_symlink()
        }
        #[cfg(not(windows))]
        Ok(meta) => meta.file_type().is_symlink(),
        Err(_) => true,
    }
}

/// 専用フォルダーを使っている接続の数。同期はこの Mutex で直列化する。
static USERS: Mutex<u32> = Mutex::new(0);

const CONFIG: &str = "# LLMFileRename 専用の Codex 設定（起動のたびに書き直します）\n\
project_doc_max_bytes = 0\n\
sandbox_mode = \"read-only\"\n\
\n\
[features]\n\
apps = false\n\
plugins = false\n\
memories = false\n\
hooks = false\n\
browser_use = false\n\
computer_use = false\n\
skill_search = false\n\
shell_tool = false\n\
unified_exec = false\n\
view_image = false\n\
image_generation = false\n\
multi_agent = false\n\
js_repl = false\n";

/// 専用フォルダー。env `LLMFR_CODEX_HOME_DIR`（テスト用）→ `%LOCALAPPDATA%\LLMFileRename\codex-home`。
pub(crate) fn dedicated_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("LLMFR_CODEX_HOME_DIR") {
        return Ok(PathBuf::from(dir));
    }
    std::env::var_os("LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join("LLMFileRename").join("codex-home"))
        .ok_or_else(|| "LOCALAPPDATA が見つからず、Codex 用フォルダーを作れません。".to_owned())
}

/// 通常の Codex の場所。env `CODEX_HOME` → `%USERPROFILE%\.codex`。
pub(crate) fn normal_dir() -> Result<PathBuf, String> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".codex")))
        .ok_or_else(|| "通常の Codex の場所（.codex）が見つかりません。".to_owned())
}

/// 専用フォルダーを使い始める。最初の 1 件目で通常側から auth.json を取り込む。
pub(crate) fn acquire() -> Result<PathBuf, String> {
    let dedicated = dedicated_dir()?;
    let normal = normal_dir()?;
    let mut users = USERS.lock().unwrap_or_else(|e| e.into_inner());
    if *users == 0 {
        // 前回、途中で終わって残った会話の記録があれば消してから使う。
        clear_records(&normal, &dedicated);
        sync_in(&normal, &dedicated)?;
        mark_in_use(&dedicated);
    }
    *users += 1;
    Ok(dedicated)
}

/// このプロセスが使っている印を置く（削除を共有しないで開いておく）。
fn mark_in_use(dedicated: &Path) {
    let path = dedicated.join(format!("{IN_USE_PREFIX}{}.lock", uuid::Uuid::new_v4().simple()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0x1 | 0x2); // 読み取り・書き込みだけ共有（削除させない）
    }
    if let Ok(file) = options.open(&path) {
        *IN_USE.lock().unwrap_or_else(|e| e.into_inner()) = Some((path, file));
    }
}

fn unmark_in_use() {
    if let Some((path, file)) = IN_USE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
}

/// ほかのプロセスが使っていなければ true（終わったプロセスの印は消す）。
fn no_other_users(dedicated: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dedicated) else { return false };
    let mut free = true;
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(IN_USE_PREFIX) {
            // 開いているプロセスがあれば消せない（= 使用中）。
            free &= std::fs::remove_file(entry.path()).is_ok();
        }
    }
    free
}

/// フォルダーを中身ごと消す。`remove_dir_all` が環境によって失敗する（OS エラー 4395 など）ので、
/// 1 つずつ消す。リンク（ジャンクションなど）はリンクそのものだけを消し、先はたどらない。
fn remove_tree(path: &Path) -> std::io::Result<()> {
    if is_link(path) {
        return std::fs::remove_dir(path).or_else(|_| std::fs::remove_file(path));
    }
    for entry in std::fs::read_dir(path)?.flatten() {
        let child = entry.path();
        let _ = if is_link(&child) {
            std::fs::remove_dir(&child).or_else(|_| std::fs::remove_file(&child))
        } else if entry.file_type().is_ok_and(|t| t.is_dir()) {
            remove_tree(&child)
        } else {
            std::fs::remove_file(&child)
        };
    }
    std::fs::remove_dir(path)
}

/// 専用フォルダーから、会話の記録（`RECORD_DIRS`・`RECORD_FILES`・データベース）を消す。
/// 次の場合は何もしない: 専用フォルダーが通常の Codex と同じ場所・リンクになっている・
/// アプリが同期した印（`llmfr-sync.json`）が無い・ほかのアプリのプロセスが使っている。
/// Codex のプロセスが終わりきるまで消せないことがあるので少しだけやり直し、残ればログに書く。
pub(crate) fn clear_records(normal: &Path, dedicated: &Path) {
    if same_dir(normal, dedicated) || is_link(dedicated) || !dedicated.join(RECORD).is_file() {
        return;
    }
    if !no_other_users(dedicated) {
        return;
    }
    let mut left = Vec::new();
    for attempt in 0..4 {
        let Ok(entries) = std::fs::read_dir(dedicated) else { return };
        left.clear();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_record(&name) {
                continue;
            }
            let path = entry.path();
            let removed = if is_link(&path) {
                std::fs::remove_dir(&path).or_else(|_| std::fs::remove_file(&path))
            } else if entry.file_type().is_ok_and(|t| t.is_dir()) {
                remove_tree(&path)
            } else {
                std::fs::remove_file(&path)
            };
            if removed.is_err() && path.exists() {
                left.push(name);
            }
        }
        if left.is_empty() || attempt == 3 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    if !left.is_empty() {
        crate::log_line(&format!("Codex の会話の記録を消せませんでした（次に使うときに再び消します）: {}", left.join(", ")));
    }
}

/// テスト用: 同期はせず、設定ファイルだけを書いた専用フォルダーを用意する。
pub(crate) fn prepare_test_home(dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Codex 用フォルダーを作成できません ({e})"))?;
    std::fs::write(dir.join("config.toml"), CONFIG).map_err(|e| format!("Codex 用の設定を書き込めません ({e})"))?;
    Ok(dir.to_path_buf())
}

/// `acquire` した専用フォルダー。手放すとき（途中で中止されて捨てられた場合も）に `release` する。
pub(crate) struct Lease {
    home: PathBuf,
}

impl Lease {
    pub(crate) fn acquire() -> Result<Self, String> {
        acquire().map(|home| Self { home })
    }

    pub(crate) fn home(&self) -> &Path {
        &self.home
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        release();
    }
}

/// 専用フォルダーの使用を終える。最後の 1 件が終わったら、更新された auth.json を通常側へ戻す。
pub(crate) fn release() {
    let mut users = USERS.lock().unwrap_or_else(|e| e.into_inner());
    if *users == 0 {
        return;
    }
    *users -= 1;
    if *users == 0 {
        unmark_in_use();
        if let (Ok(dedicated), Ok(normal)) = (dedicated_dir(), normal_dir()) {
            let _ = sync_out(&normal, &dedicated);
            // 会話の記録（命名に使った本文・画像の写し）を残さない。
            clear_records(&normal, &dedicated);
        }
    }
}

fn hash_bytes(bytes: &[u8]) -> String {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn read_opt(path: &Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

/// 一時ファイルに書いてから rename する（途中で壊れたファイルを残さない）。
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = path.with_extension("llmfr-tmp");
    std::fs::write(&temp, bytes).map_err(|e| format!("ログイン情報を書き込めません ({e})"))?;
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("ログイン情報を更新できません ({e})")
    })
}

fn last_refresh(bytes: &[u8]) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    chrono::DateTime::parse_from_rfc3339(value["last_refresh"].as_str()?).ok()
}

struct Record {
    normal: String,
    dedicated: String,
}

fn read_record(dedicated: &Path) -> Option<Record> {
    let value: Value = serde_json::from_slice(&read_opt(&dedicated.join(RECORD))?).ok()?;
    Some(Record {
        normal: value["normalHash"].as_str()?.to_owned(),
        dedicated: value["dedicatedHash"].as_str()?.to_owned(),
    })
}

fn write_record(dedicated: &Path, normal_hash: &str, dedicated_hash: &str) -> Result<(), String> {
    let text = json!({"normalHash": normal_hash, "dedicatedHash": dedicated_hash}).to_string();
    write_atomic(&dedicated.join(RECORD), text.as_bytes())
}

/// 通常側の設定がキーリング保存なら対象外。
fn check_store(normal: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(normal.join("config.toml")).unwrap_or_default();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("cli_auth_credentials_store") {
            if rest.contains("keyring") {
                return Err("Codex のログイン情報がキーリングに保存されているため、本アプリでは使えません（cli_auth_credentials_store を file にしてください）。".into());
            }
        }
    }
    Ok(())
}

/// 通常側と専用側の食い違いを解消する（コピー時の記録と比べる）。
fn reconcile(normal: &Path, dedicated: &Path) -> Result<(), String> {
    let Some(record) = read_record(dedicated) else { return Ok(()) };
    let (Some(d), Some(n)) = (read_opt(&dedicated.join(AUTH)), read_opt(&normal.join(AUTH))) else {
        return Ok(());
    };
    let (dh, nh) = (hash_bytes(&d), hash_bytes(&n));
    if dh == record.dedicated {
        return Ok(()); // 専用側は変わっていない
    }
    let dedicated_newer = match (last_refresh(&d), last_refresh(&n)) {
        (Some(a), Some(b)) => a >= b,
        _ => true,
    };
    if nh == record.normal && dedicated_newer {
        // 専用側だけが更新された: 通常側へ書き戻す。
        write_atomic(&normal.join(AUTH), &d)?;
        write_record(dedicated, &dh, &dh)
    } else {
        // 通常側も変わった（または専用側が古い）: 通常側を優先して専用側を上書きする。
        write_atomic(&dedicated.join(AUTH), &n)?;
        write_record(dedicated, &nh, &nh)
    }
}

/// 2 つのパスが同じフォルダーを指すか（大文字・小文字と末尾の区切りを無視。実在すれば実際の場所で比べる）。
fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        std::fs::canonicalize(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    norm(a) == norm(b)
}

/// 使い始め: 食い違いを解消し、通常側の auth.json を専用側へコピーして config.toml を書く。
pub(crate) fn sync_in(normal: &Path, dedicated: &Path) -> Result<(), String> {
    // 専用フォルダーが通常の Codex と同じ場所だと、普段の設定（config.toml）を書き換えてしまう。
    if same_dir(normal, dedicated) {
        return Err("Codex 用フォルダーが通常の Codex のフォルダーと同じ場所です。普段の設定を書き換えないよう、処理を中止しました（LLMFR_CODEX_HOME_DIR を確認してください）。".into());
    }
    check_store(normal)?;
    std::fs::create_dir_all(dedicated).map_err(|e| format!("Codex 用フォルダーを作成できません ({e})"))?;
    reconcile(normal, dedicated)?;
    let auth = read_opt(&normal.join(AUTH)).ok_or_else(|| {
        "Codex にサインインしていません。ChatGPT アカウントでサインインしてください: codex login".to_owned()
    })?;
    let mode = serde_json::from_slice::<Value>(&auth)
        .ok()
        .and_then(|v| v["auth_mode"].as_str().map(str::to_owned));
    if mode.as_deref() != Some("chatgpt") {
        return Err("Codex が ChatGPT アカウントでサインインしていません（API キーでは API 料金が発生します）。ChatGPT アカウントでサインインしてください: codex login".into());
    }
    std::fs::write(dedicated.join("config.toml"), CONFIG)
        .map_err(|e| format!("Codex 用の設定を書き込めません ({e})"))?;
    write_atomic(&dedicated.join(AUTH), &auth)?;
    let hash = hash_bytes(&auth);
    write_record(dedicated, &hash, &hash)
}

/// 使い終わり: 専用側で更新されていれば通常側へ戻す。
pub(crate) fn sync_out(normal: &Path, dedicated: &Path) -> Result<(), String> {
    reconcile(normal, dedicated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth(mode: &str, refresh: &str, token: &str) -> Vec<u8> {
        json!({"auth_mode": mode, "OPENAI_API_KEY": null,
               "tokens": {"refresh_token": token}, "last_refresh": refresh})
        .to_string()
        .into_bytes()
    }

    fn setup(content: &[u8]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let normal = root.path().join("normal");
        let dedicated = root.path().join("app");
        std::fs::create_dir_all(&normal).unwrap();
        std::fs::write(normal.join(AUTH), content).unwrap();
        (root, normal, dedicated)
    }

    #[test]
    fn clears_only_known_conversation_records() {
        let (_dir, normal, dedicated) = setup(&auth("chatgpt", "r1", "t1"));
        sync_in(&normal, &dedicated).unwrap();
        std::fs::create_dir_all(dedicated.join("sessions").join("2026")).unwrap();
        std::fs::write(dedicated.join("sessions").join("2026").join("rollout.jsonl"), "本文").unwrap();
        std::fs::write(dedicated.join("state_5.sqlite"), "x").unwrap();
        std::fs::write(dedicated.join("state_5.sqlite-wal"), "x").unwrap();
        std::fs::write(dedicated.join("session_index.jsonl"), "x").unwrap();
        std::fs::write(dedicated.join("models_cache.json"), "{}").unwrap();
        std::fs::write(dedicated.join("unknown.txt"), "知らないファイル").unwrap();
        clear_records(&normal, &dedicated);
        let mut left: Vec<String> = std::fs::read_dir(&dedicated)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, [AUTH, "config.toml", RECORD, "models_cache.json", "unknown.txt"]);

        // 通常の Codex のフォルダー・同期の印が無いフォルダーは何も消さない
        std::fs::write(normal.join("history.jsonl"), "普段の記録").unwrap();
        clear_records(&normal, &normal);
        assert!(normal.join("history.jsonl").is_file());
        let other = _dir.path().join("other");
        std::fs::create_dir_all(other.join("sessions")).unwrap();
        clear_records(&normal, &other);
        assert!(other.join("sessions").is_dir());

        // ほかのプロセスが使っている間は消さない（印のファイルを開いたままにして再現）
        std::fs::create_dir_all(dedicated.join("sessions")).unwrap();
        mark_in_use(&dedicated);
        let held = IN_USE.lock().unwrap().take();
        clear_records(&normal, &dedicated);
        assert!(dedicated.join("sessions").is_dir());
        drop(held);
        clear_records(&normal, &dedicated);
        assert!(!dedicated.join("sessions").exists());
    }

    #[test]
    fn remove_tree_does_not_follow_junctions() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("keep.txt"), "残す").unwrap();
        let tree = dir.path().join("sessions");
        std::fs::create_dir_all(&tree).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(tree.join("link"))
            .arg(&target)
            .output()
            .is_ok_and(|o| o.status.success());
        if !made {
            return;
        }
        remove_tree(&tree).unwrap();
        assert!(!tree.exists());
        assert!(target.join("keep.txt").is_file(), "リンク先は消さない");
    }

    #[test]
    fn copies_login_and_writes_isolated_config() {
        let a = auth("chatgpt", "2026-01-01T00:00:00Z", "t1");
        let (_r, normal, ded) = setup(&a);
        sync_in(&normal, &ded).unwrap();
        assert_eq!(std::fs::read(ded.join(AUTH)).unwrap(), a);
        let config = std::fs::read_to_string(ded.join("config.toml")).unwrap();
        assert!(config.contains("project_doc_max_bytes = 0"));
        assert!(!config.contains("mcp_servers"));
    }

    #[test]
    fn refuses_when_dedicated_is_the_normal_home() {
        let (_r, normal, _ded) = setup(&auth("chatgpt", "2026-01-01T00:00:00Z", "t1"));
        let before = std::fs::read(normal.join("config.toml")).ok();
        assert!(sync_in(&normal, &normal).is_err());
        assert_eq!(std::fs::read(normal.join("config.toml")).ok(), before);
    }

    #[test]
    fn refuses_api_key_login_and_keyring_store() {
        let (_r, normal, ded) = setup(&auth("apikey", "2026-01-01T00:00:00Z", "t"));
        let error = sync_in(&normal, &ded).unwrap_err();
        assert!(error.contains("ChatGPT"));
        assert!(!ded.join(AUTH).exists());

        let (_r2, normal2, ded2) = setup(&auth("chatgpt", "2026-01-01T00:00:00Z", "t"));
        std::fs::write(normal2.join("config.toml"), "cli_auth_credentials_store = \"keyring\"\n").unwrap();
        assert!(sync_in(&normal2, &ded2).unwrap_err().contains("キーリング"));
    }

    #[test]
    fn writes_back_refreshed_login_when_normal_is_unchanged() {
        let (_r, normal, ded) = setup(&auth("chatgpt", "2026-01-01T00:00:00Z", "old"));
        sync_in(&normal, &ded).unwrap();
        let refreshed = auth("chatgpt", "2026-01-02T00:00:00Z", "new");
        std::fs::write(ded.join(AUTH), &refreshed).unwrap();
        sync_out(&normal, &ded).unwrap();
        assert_eq!(std::fs::read(normal.join(AUTH)).unwrap(), refreshed);
        // 一時ファイルは残らない。
        assert!(!normal.join("auth.llmfr-tmp").exists());
    }

    #[test]
    fn normal_wins_when_both_changed() {
        let (_r, normal, ded) = setup(&auth("chatgpt", "2026-01-01T00:00:00Z", "old"));
        sync_in(&normal, &ded).unwrap();
        std::fs::write(ded.join(AUTH), auth("chatgpt", "2026-01-02T00:00:00Z", "ded")).unwrap();
        let newer_normal = auth("chatgpt", "2026-01-03T00:00:00Z", "normal");
        std::fs::write(normal.join(AUTH), &newer_normal).unwrap();
        sync_out(&normal, &ded).unwrap();
        assert_eq!(std::fs::read(normal.join(AUTH)).unwrap(), newer_normal);
        assert_eq!(std::fs::read(ded.join(AUTH)).unwrap(), newer_normal);
    }

    #[test]
    fn leaves_files_alone_when_dedicated_is_unchanged() {
        let a = auth("chatgpt", "2026-01-01T00:00:00Z", "t");
        let (_r, normal, ded) = setup(&a);
        sync_in(&normal, &ded).unwrap();
        let updated_normal = auth("chatgpt", "2026-01-05T00:00:00Z", "n2");
        std::fs::write(normal.join(AUTH), &updated_normal).unwrap();
        sync_out(&normal, &ded).unwrap();
        assert_eq!(std::fs::read(normal.join(AUTH)).unwrap(), updated_normal);
        // 次の使い始めで通常側の新しい内容を取り込む。
        sync_in(&normal, &ded).unwrap();
        assert_eq!(std::fs::read(ded.join(AUTH)).unwrap(), updated_normal);
    }

    #[test]
    fn syncs_back_before_next_use_if_previous_run_was_cut_short() {
        // 前回、終了時の書き戻しが行われなかった場合でも、次の使い始めで書き戻す。
        let (_r, normal, ded) = setup(&auth("chatgpt", "2026-01-01T00:00:00Z", "old"));
        sync_in(&normal, &ded).unwrap();
        let refreshed = auth("chatgpt", "2026-01-02T00:00:00Z", "new");
        std::fs::write(ded.join(AUTH), &refreshed).unwrap();
        sync_in(&normal, &ded).unwrap();
        assert_eq!(std::fs::read(normal.join(AUTH)).unwrap(), refreshed);
        assert_eq!(std::fs::read(ded.join(AUTH)).unwrap(), refreshed);
    }
}

