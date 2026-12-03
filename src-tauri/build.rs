use std::{env, fs, path::{Path, PathBuf}, process::Command};

fn main() {
    third_party_licenses();
    tauri_build::build();
}

/// 第三者のライセンス一覧を、この版（feature）に入るものだけで作り、exe に埋め込む（`OUT_DIR` に書く）。
/// 一覧は配布アーカイブの THIRD_PARTY_LICENSES.txt と同じスクリプト（tools/third_party_licenses.py）で作る。
/// Python が無いなどで作れないときは、案内の文だけを埋め込んで警告を出す（ビルドは止めない）。
fn third_party_licenses() {
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("THIRD_PARTY_LICENSES.txt");
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR")).join("..");
    for path in ["src-tauri/Cargo.toml", "src-tauri/Cargo.lock", "package.json", "package-lock.json", "tools/third_party_licenses.py", "tools/licenses"] {
        println!("cargo:rerun-if-changed={}", root.join(path).display());
    }
    let edition = if env::var_os("CARGO_FEATURE_BEDROCK").is_some() { "business" } else { "standard" };
    let script = root.join("tools").join("third_party_licenses.py");
    let made = Command::new("python")
        .arg(&script)
        .arg(&out)
        .args(["--edition", edition])
        .output();
    match made {
        Ok(output) if output.status.success() && out.is_file() => {}
        Ok(output) => fallback(&out, &format!("終了コード {:?}", output.status.code())),
        Err(error) => fallback(&out, &error.to_string()),
    }
}

fn fallback(out: &Path, reason: &str) {
    println!("cargo:warning=第三者のライセンス一覧を作れませんでした（{reason}）。案内の文だけを埋め込みます。");
    let text = "第三者のソフトウェアのライセンスは、配布アーカイブの THIRD_PARTY_LICENSES.txt を参照してください。\n";
    fs::write(out, text).expect("write fallback licenses");
}
