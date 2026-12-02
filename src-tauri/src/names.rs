//! 同じフォルダで命名案の名前が重ならないようにする。
//!
//! 命名案は 1 ファイルずつ別々に（並行して）作るので、LLM からはほかのファイルの命名案が見えない。
//! そこでアプリが「フォルダごとの使用済みの名前」を持ち、
//! 1. 指示文に使用済みの名前を入れる、
//! 2. それでも重なったら、その名前を使用済みと伝えて 1 回だけ聞き直す、
//! 3. なお重なれば連番（`_2`, `_3`, …）を付ける。

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use crate::model::{FileEntry, RenameRequest, RulePreset};

/// 指示文に載せる使用済みの名前の上限（多すぎると指示文が長くなる）。
const MAX_LISTED: usize = 150;

/// 1 ファイル分の、同じフォルダの名前の情報（指示文用）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FolderNames {
    /// フォルダ名（パス全体ではなく最後の部分）。
    pub folder: String,
    /// 同じ拡張子の使用済みの名前（拡張子付き）。
    pub taken: Vec<String>,
    /// `taken` に載せきれなかった件数。
    pub omitted: usize,
    /// 前回の命名案で、ほかのファイルと重なった名前（聞き直しのとき）。
    pub rejected: Option<String>,
}

#[derive(Default)]
pub struct NameRegistry {
    /// フォルダ → 名前（小文字）→ 表示用の名前。
    folders: HashMap<String, HashMap<String, String>>,
    /// パス（小文字）→ フォルダの実体の場所（ジャンクション・シンボリックリンクを解決したもの）。
    /// 同じフォルダを別のパスで追加しても、同じフォルダとして数える。
    resolved: HashMap<String, String>,
}

fn path_text(dir: &Path) -> String {
    dir.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase()
}

/// フォルダの実体の場所（解決できなければパスそのもの）。
fn resolve(dir: &Path) -> String {
    std::fs::canonicalize(dir).map(|real| path_text(&real)).unwrap_or_else(|_| path_text(dir))
}

fn parent(path: &str) -> PathBuf {
    Path::new(path).parent().map(Path::to_path_buf).unwrap_or_default()
}

fn extension_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

impl NameRegistry {
    /// 対象ファイルのフォルダにある名前と、今回は作り直さない行の命名案（`reserved`）を使用済みにする。
    pub fn new(files: &[FileEntry], reserved: &[RenameRequest]) -> Self {
        let mut registry = Self::default();
        let mut dirs: HashSet<PathBuf> = files.iter().map(|f| parent(&f.path)).collect();
        dirs.extend(reserved.iter().map(|r| parent(&r.path)));
        for dir in &dirs {
            registry.resolved.insert(path_text(dir), resolve(dir));
        }
        let dirs: HashSet<PathBuf> = files.iter().map(|f| parent(&f.path)).collect();
        for dir in dirs {
            let names = std::fs::read_dir(&dir)
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for name in names {
                registry.insert(&dir, &name);
            }
        }
        for file in files {
            registry.insert(&parent(&file.path), &file.name);
        }
        for r in reserved {
            if !r.new_name.trim().is_empty() {
                registry.insert(&parent(&r.path), &r.new_name);
            }
        }
        registry
    }

    fn folder_key(&self, dir: &Path) -> String {
        let text = path_text(dir);
        self.resolved.get(&text).cloned().unwrap_or(text)
    }

    fn insert(&mut self, dir: &Path, name: &str) {
        let key = self.folder_key(dir);
        self.folders
            .entry(key)
            .or_default()
            .insert(name.to_lowercase(), name.to_owned());
    }

    /// `file` の新しい名前 `new_name`（拡張子付き）が使えるか。自分の今の名前は使える。
    pub fn is_free(&self, file: &FileEntry, new_name: &str) -> bool {
        let lower = new_name.to_lowercase();
        if lower == file.name.to_lowercase() {
            return true;
        }
        !self
            .folders
            .get(&self.folder_key(&parent(&file.path)))
            .is_some_and(|names| names.contains_key(&lower))
    }

    /// 空いていれば使用済みにして true。
    pub fn claim(&mut self, file: &FileEntry, new_name: &str) -> bool {
        if !self.is_free(file, new_name) {
            return false;
        }
        self.insert(&parent(&file.path), new_name);
        true
    }

    /// 指示文に載せる、同じフォルダ・同じ拡張子の使用済みの名前（自分の今の名前は除く）。
    pub fn folder_names(&self, file: &FileEntry) -> FolderNames {
        let dir = parent(&file.path);
        let own = file.name.to_lowercase();
        let mut taken: Vec<String> = self
            .folders
            .get(&self.folder_key(&dir))
            .map(|names| {
                names
                    .iter()
                    .filter(|(lower, _)| **lower != own && extension_of(lower) == file.extension)
                    .map(|(_, shown)| shown.clone())
                    .collect()
            })
            .unwrap_or_default();
        taken.sort();
        let omitted = taken.len().saturating_sub(MAX_LISTED);
        taken.truncate(MAX_LISTED);
        FolderNames {
            folder: dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            taken,
            omitted,
            rejected: None,
        }
    }

    /// `stem` に連番を付けて、空いている名前を使用済みにして返す（拡張子なしの名前）。
    /// 最大文字数の中で連番を付けられない（番号だけでも収まらない）場合は None。
    pub fn claim_numbered(&mut self, file: &FileEntry, stem: &str, preset: &RulePreset) -> Option<String> {
        let separator = if preset.separator.is_empty() || preset.separator.contains(crate::rules::FORBIDDEN) {
            "_"
        } else {
            preset.separator.as_str()
        };
        let max = preset.max_length.max(1);
        let mut n = 2u64;
        loop {
            let number = n.to_string();
            let suffix = format!("{separator}{number}");
            // 最大文字数に収まるよう、元の名前を削って連番を付ける。番号だけでも収まらなければ諦める
            // （最大文字数が極端に小さく、短い番号が使い切られたとき）。
            let candidate = if number.chars().count() > max {
                return None;
            } else {
                let keep = max.saturating_sub(suffix.chars().count());
                let base: String = stem.chars().take(keep).collect();
                let base = base.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
                if base.is_empty() {
                    number
                } else {
                    format!("{base}{suffix}")
                }
            };
            if self.claim(file, &crate::rules::with_extension(&candidate, &file.extension)) {
                return Some(candidate);
            }
            n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FileKind;

    fn entry(dir: &Path, name: &str) -> FileEntry {
        FileEntry {
            id: name.into(),
            path: dir.join(name).to_string_lossy().into_owned(),
            name: name.into(),
            extension: extension_of(name),
            kind: FileKind::Pdf,
            size: 0,
            modified: None,
            file_key: None,
        }
    }

    #[test]
    fn existing_and_claimed_names_are_taken_per_folder() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("見積書.pdf"), b"x").unwrap();
        std::fs::write(dir.path().join("a.pdf"), b"x").unwrap();
        std::fs::write(dir.path().join("b.pdf"), b"x").unwrap();
        std::fs::write(other.path().join("c.pdf"), b"x").unwrap();
        let (a, b, c) = (entry(dir.path(), "a.pdf"), entry(dir.path(), "b.pdf"), entry(other.path(), "c.pdf"));
        let mut reg = NameRegistry::new(&[a.clone(), b.clone(), c.clone()], &[]);

        // 既存のファイルと同じ名前（大文字・小文字は区別しない）は使えない。自分の今の名前は使える。
        assert!(!reg.is_free(&a, "見積書.PDF"));
        assert!(reg.is_free(&a, "A.pdf"));
        assert!(!reg.is_free(&a, "b.pdf"));
        // 別のフォルダなら同じ名前を使える。
        assert!(reg.claim(&a, "請求書.pdf"));
        assert!(!reg.claim(&b, "請求書.pdf"));
        assert!(reg.claim(&c, "請求書.pdf"));
        assert_eq!(reg.claim_numbered(&b, "請求書", &RulePreset::default()).as_deref(), Some("請求書_2"));
        assert_eq!(reg.claim_numbered(&b, "請求書", &RulePreset::default()).as_deref(), Some("請求書_3"));

        let names = reg.folder_names(&a);
        assert!(names.taken.contains(&"見積書.pdf".to_owned()));
        assert!(names.taken.contains(&"請求書_2.pdf".to_owned()));
        assert!(!names.taken.contains(&"a.pdf".to_owned()));
    }

    #[test]
    fn same_folder_through_another_path_is_one_folder() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = dir.path().join("link");
        // ジャンクション（管理者権限なしで作れる）。作れない環境では確かめない。
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .output()
            .is_ok_and(|o| o.status.success());
        if !made {
            return;
        }
        std::fs::write(real.join("a.pdf"), b"x").unwrap();
        std::fs::write(real.join("b.pdf"), b"x").unwrap();
        let (a, b) = (entry(&real, "a.pdf"), entry(&link, "b.pdf"));
        let mut reg = NameRegistry::new(&[a.clone(), b.clone()], &[]);
        assert!(reg.claim(&a, "見積書.pdf"));
        assert!(!reg.claim(&b, "見積書.pdf"), "別のパスでも同じフォルダ");
    }

    #[test]
    fn reserved_proposals_and_length_limit() {
        let dir = tempfile::tempdir().unwrap();
        let a = entry(dir.path(), "a.pdf");
        let reserved = RenameRequest { file_id: "x".into(), path: dir.path().join("x.pdf").to_string_lossy().into_owned(), new_name: "abcde.pdf".into(), file_key: None };
        let mut reg = NameRegistry::new(std::slice::from_ref(&a), &[reserved]);
        assert!(!reg.is_free(&a, "abcde.pdf"));
        let preset = RulePreset { max_length: 5, ..RulePreset::default() };
        assert_eq!(reg.claim_numbered(&a, "abcde", &preset).as_deref(), Some("abc_2"));
        // 連番の区切りと番号だけで最大文字数になる場合も、上限を超えない
        let tiny = RulePreset { max_length: 2, ..RulePreset::default() };
        assert_eq!(reg.claim_numbered(&a, "abcde", &tiny).as_deref(), Some("2"));
        assert_eq!(reg.claim_numbered(&a, "abcde", &tiny).as_deref(), Some("3"));
        // 番号だけでも収まらなくなったら、上限を超えずに諦める
        let one = RulePreset { max_length: 1, ..RulePreset::default() };
        for _ in 4..=9 {
            assert!(reg.claim_numbered(&a, "abcde", &one).is_some());
        }
        assert_eq!(reg.claim_numbered(&a, "abcde", &one), None);
    }
}
