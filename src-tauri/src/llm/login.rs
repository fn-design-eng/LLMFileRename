//! ログイン状態の確認。サブスク以外（API キー課金）で動かさないための関門。

use std::{process::Stdio, time::Duration};

#[cfg(feature = "subscription")]
use serde_json::Value;
use tokio::{process::Command, time::timeout};

use crate::model::{ConnectionCheck, ConnectionSettings, Provider};

const CHECK_TIMEOUT: Duration = Duration::from_secs(25);

#[cfg(feature = "subscription")]
/// サブスク接続で子プロセスから必ず外す環境変数（API 課金・別経路に切り替わるもの）。
pub(crate) const CLAUDE_REMOVED_ENV: &[&str] = &[
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_MANTLE",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_GATEWAY",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_BEDROCK_BASE_URL",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
    "CLAUDE_CODE_EFFORT_LEVEL",
    "MAX_THINKING_TOKENS",
    // アダプターが読む、接続先・本体・モデル・記録を切り替える設定
    "ANTHROPIC_VERTEX_BASE_URL",
    "ANTHROPIC_CUSTOM_MODEL_OPTION",
    "CLAUDE_MODEL_CONFIG",
    "CLAUDE_CODE_EXECUTABLE",
    "CLAUDE_AGENT_LOGS",
    "CLAUDE_CODE_REMOTE",
    "IS_SANDBOX",
];

#[cfg(feature = "subscription")]
pub(crate) const CODEX_REMOVED_ENV: &[&str] = &[
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "OPENAI_BASE_URL",
    "OPENAI_ORGANIZATION",
    "OPENAI_PROJECT",
    "AZURE_OPENAI_API_KEY",
    // codex-acp が読む、接続先・設定・権限・記録を切り替える設定
    "CODEX_CONFIG",
    "MODEL_PROVIDER",
    "INITIAL_AGENT_MODE",
    "DISABLE_MCP_CONFIG_FILTERING",
    "DEFAULT_AUTH_REQUEST",
    "APP_SERVER_LOGS",
    "CODEX_MANAGED_CONFIG_PATH",
];

/// Bedrock 接続で外す、AWS の別経路の認証情報。
#[cfg(feature = "bedrock")]
pub(crate) const AWS_REMOVED_ENV: &[&str] = &[
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_SECURITY_TOKEN",
    "AWS_BEARER_TOKEN_BEDROCK",
    "AWS_WEB_IDENTITY_TOKEN_FILE",
    "AWS_ROLE_ARN",
    "AWS_ROLE_SESSION_NAME",
    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
    "AWS_ENDPOINT_URL",
    "AWS_ENDPOINT_URL_BEDROCK",
    "AWS_ENDPOINT_URL_BEDROCK_RUNTIME",
    "AWS_STS_ENDPOINT_URL",
    "ANTHROPIC_BEDROCK_BASE_URL",
];

pub(crate) fn hide_console(command: &mut Command) {
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    #[cfg(not(windows))]
    let _ = command;
}

#[cfg(feature = "subscription")]
struct CliOutput {
    success: bool,
    text: String,
}

/// CLI の結果。標準出力と標準エラーを分けて持つ（標準出力に秘密の値が入るコマンドがあるため）。
pub(crate) struct RawOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

#[cfg(feature = "subscription")]
/// `cmd /c <program> <args>` で CLI を実行する（`.cmd` 形式の導入でも動くように）。
pub(crate) async fn run_cli_raw<V: AsRef<std::ffi::OsStr>>(
    program: &str,
    args: &[&str],
    removed_env: &[&str],
    set_env: &[(&str, V)],
) -> Result<RawOutput, String> {
    // npm で入れた claude・codex は .cmd なので cmd.exe 経由で起動する（引数は固定の文字だけ）。
    let mut command = Command::new("cmd.exe");
    command.args(["/d", "/c", program]).args(args);
    run_command(command, program, removed_env, set_env).await
}

#[cfg(feature = "bedrock")]
/// 実行ファイル（aws.exe など）を、シェルを通さずに直接起動する。設定の値（プロファイル名など）を
/// 引数に入れるときはこちらを使う（cmd.exe に解釈させない）。
pub(crate) async fn run_exe_raw<V: AsRef<std::ffi::OsStr>>(
    program: &str,
    args: &[&str],
    removed_env: &[&str],
    set_env: &[(&str, V)],
) -> Result<RawOutput, String> {
    let mut command = Command::new(program);
    command.args(args);
    run_command(command, program, removed_env, set_env).await
}

async fn run_command<V: AsRef<std::ffi::OsStr>>(
    mut command: Command,
    program: &str,
    removed_env: &[&str],
    set_env: &[(&str, V)],
) -> Result<RawOutput, String> {
    hide_console(&mut command);
    for variable in removed_env {
        command.env_remove(variable);
    }
    for (name, value) in set_env {
        command.env(name, value);
    }
    let output = timeout(
        CHECK_TIMEOUT,
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| format!("`{program}` の応答がありませんでした（{}秒）。", CHECK_TIMEOUT.as_secs()))?
    .map_err(|error| format!("`{program}` を実行できません ({error})"))?;
    Ok(RawOutput {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(feature = "subscription")]
async fn run_cli(
    program: &str,
    args: &[&str],
    removed_env: &[&str],
    set_env: &[(&str, &std::path::Path)],
) -> Result<CliOutput, String> {
    let output = run_cli_raw(program, args, removed_env, set_env).await?;
    Ok(CliOutput { success: output.success, text: format!("{}
{}", output.stdout, output.stderr) })
}

pub async fn check(settings: &ConnectionSettings) -> ConnectionCheck {
    match settings.provider {
        #[cfg(feature = "subscription")]
        Provider::ClaudeSubscription => check_claude().await,
        #[cfg(feature = "subscription")]
        Provider::ChatGptSubscription => check_codex().await,
        #[cfg(feature = "bedrock")]
        Provider::ClaudeBedrock => check_bedrock(settings).await,
        #[cfg(not(feature = "bedrock"))]
        Provider::ClaudeBedrock => ng(super::SUBSCRIPTION_ONLY),
        #[cfg(not(feature = "subscription"))]
        Provider::ClaudeSubscription | Provider::ChatGptSubscription => ng(super::BEDROCK_ONLY),
    }
}

fn ng(message: impl Into<String>) -> ConnectionCheck {
    ConnectionCheck { ok: false, message: message.into() }
}

fn ok(message: impl Into<String>) -> ConnectionCheck {
    ConnectionCheck { ok: true, message: message.into() }
}

#[cfg(feature = "subscription")]
async fn check_claude() -> ConnectionCheck {
    // アダプターに渡すのと同じ環境（API キー系なし）で状態を見る。
    match run_cli("claude", &["auth", "status"], CLAUDE_REMOVED_ENV, &[]).await {
        Ok(output) => require_success(judge_claude(&output.text), output.success, "claude auth status"),
        Err(error) => ng(format!("{error} Claude Code がインストールされているか確認してください。")),
    }
}

#[cfg(feature = "subscription")]
/// 出力がサインイン済みに見えても、コマンドが失敗で終わっていれば通さない（サブスクの確認を確実にするため）。
fn require_success(check: ConnectionCheck, success: bool, command: &str) -> ConnectionCheck {
    if check.ok && !success {
        ng(format!("`{command}` が失敗で終了したため、サブスクでサインインしているか確認できませんでした。ターミナルで `{command}` を実行して確認してください。"))
    } else {
        check
    }
}

#[cfg(feature = "subscription")]
fn judge_claude(text: &str) -> ConnectionCheck {
    let json = text
        .find('{')
        .zip(text.rfind('}'))
        .and_then(|(start, end)| serde_json::from_str::<Value>(&text[start..=end]).ok());
    let Some(status) = json else {
        return ng("Claude のログイン状態を読み取れませんでした。ターミナルで `claude auth login` を実行してください。");
    };
    if status["loggedIn"] != true {
        return ng("Claude にサインインしていません。ターミナルで `claude auth login` を実行し、claude.ai アカウントでサインインしてください。");
    }
    let method = status["authMethod"].as_str().unwrap_or("");
    if method != "claude.ai" {
        return ng(format!(
            "Claude が claude.ai のサブスクではなく「{method}」でサインインしています（API 料金が発生する可能性があります）。`claude auth login` で claude.ai アカウントにサインインし直してください。"
        ));
    }
    match status["subscriptionType"].as_str() {
        Some(plan) => ok(format!("Claude にサインイン済みです（claude.ai サブスク・{plan}）。")),
        None => ok("Claude にサインイン済みです（claude.ai サブスク）。"),
    }
}

#[cfg(feature = "subscription")]
async fn check_codex() -> ConnectionCheck {
    // アプリ専用の CODEX_HOME（通常側のログイン情報を取り込んだもの）で状態を見る。
    // 確認の途中で中止されても（この処理ごと捨てられても）、Lease を手放すときに使用数を戻す。
    let lease = match super::codexhome::Lease::acquire() {
        Ok(lease) => lease,
        Err(message) => return ng(message),
    };
    let result = run_cli("codex", &["login", "status"], CODEX_REMOVED_ENV, &[("CODEX_HOME", lease.home())]).await;
    drop(lease);
    match result {
        Ok(output) => require_success(judge_codex(&output.text), output.success, "codex login status"),
        Err(error) => ng(format!("{error} Codex CLI がインストールされているか確認してください。")),
    }
}

#[cfg(feature = "subscription")]
fn judge_codex(text: &str) -> ConnectionCheck {
    if text.contains("Logged in using ChatGPT") {
        ok("Codex にサインイン済みです（ChatGPT アカウント）。")
    } else if text.to_ascii_lowercase().contains("api key") {
        ng("Codex が API キーでサインインしています（API 料金が発生します）。ChatGPT アカウントでサインインしてください: codex login")
    } else {
        ng("Codex にサインインしていません。ChatGPT アカウントでサインインしてください: codex login")
    }
}

/// Bedrock の設定値を検証する。
#[cfg(feature = "bedrock")]
pub(crate) fn validate_bedrock(settings: &ConnectionSettings) -> Result<(), String> {
    let bedrock = &settings.bedrock;
    if bedrock.profile.trim().is_empty() {
        return Err("AWS プロファイル名を入力してください。".into());
    }
    if !super::bedrock::valid_profile(bedrock.profile.trim()) {
        return Err("AWS プロファイル名に使えない文字が含まれています（英数字と ._-+@=,/ のみ。先頭に - は使えません）。".into());
    }
    if bedrock.region.trim().is_empty() {
        return Err("AWS リージョンを入力してください（例: ap-northeast-1）。".into());
    }
    if !super::bedrock::valid_region(bedrock.region.trim()) {
        return Err(format!("AWS リージョン「{}」の書き方が正しくありません（例: ap-northeast-1）。", bedrock.region));
    }
    if bedrock.model_ids.iter().all(|id| id.trim().is_empty()) && settings.model.is_none() {
        return Err("Bedrock のモデル ID を 1 つ以上登録してください。".into());
    }
    Ok(())
}

#[cfg(feature = "bedrock")]
async fn check_bedrock(settings: &ConnectionSettings) -> ConnectionCheck {
    if let Err(message) = validate_bedrock(settings) {
        return ng(message);
    }
    // 命名と同じ経路（AWS CLI でプロファイルの認証情報を取り出す）で確かめる。
    let profile = &settings.bedrock.profile;
    match super::bedrock::credentials(profile, false).await {
        Ok(_) => ok(format!("AWS プロファイル「{profile}」の認証情報を取得できました。")),
        Err(message) => ng(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "subscription")]
    #[test]
    fn claude_requires_subscription_login() {
        assert!(judge_claude(r#"{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"pro"}"#).ok);
        assert!(!judge_claude(r#"{"loggedIn":true,"authMethod":"api_key"}"#).ok);
        assert!(!judge_claude(r#"{"loggedIn":false}"#).ok);
        assert!(!judge_claude("garbage").ok);
    }

    #[cfg(feature = "subscription")]
    #[test]
    fn codex_requires_chatgpt_login() {
        assert!(judge_codex("Logged in using ChatGPT").ok);
        assert!(!require_success(judge_codex("Logged in using ChatGPT"), false, "codex login status").ok);
        assert!(require_success(judge_codex("Logged in using ChatGPT"), true, "codex login status").ok);
        assert!(!judge_codex("Logged in using an API key - sk-***").ok);
        assert!(!judge_codex("Not logged in").ok);
    }

    #[cfg(feature = "bedrock")]
    #[test]
    fn bedrock_settings_are_validated() {
        let mut settings = ConnectionSettings { provider: Provider::ClaudeBedrock, ..Default::default() };
        assert!(validate_bedrock(&settings).is_err());
        settings.bedrock.profile = "p".into();
        settings.bedrock.region = "us-east-1".into();
        assert!(validate_bedrock(&settings).is_err());
        settings.bedrock.model_ids = vec!["m".into()];
        assert!(validate_bedrock(&settings).is_ok());
    }
}
