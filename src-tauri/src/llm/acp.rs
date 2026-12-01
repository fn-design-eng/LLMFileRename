//! ACP（Agent Client Protocol）クライアント。アダプターを子プロセスで起動し、stdio の JSON-RPC で話す。
//!
//! 安全のためのルール:
//! - サブスク接続では API キー系の環境変数を必ず外して起動する。
//! - セッションの cwd は毎回新しい空のフォルダー。fs / terminal 能力は宣言しない。
//! - `session/request_permission` は自分の MCP ツール以外すべて拒否する。

use std::{
    path::PathBuf,
    process::Stdio,
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::OnceCell,
    time::timeout,
};
use uuid::Uuid;

use super::{
    login::{hide_console, AWS_REMOVED_ENV, CLAUDE_REMOVED_ENV, CODEX_REMOVED_ENV},
    mcp::{ProposalEndpoint, QUALIFIED_TOOL, SERVER_NAME, TOOL_NAME},
    models::{find_option, option_value, option_values, split_model_id},
};
use crate::model::{ConnectionSettings, Provider};

const START_TIMEOUT: Duration = Duration::from_secs(40);
pub(crate) const CANCELLED: &str = "命名案の作成を中止しました。";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Adapter {
    Claude,
    Codex,
}

impl Adapter {
    pub fn of(provider: Provider) -> Self {
        match provider {
            Provider::ClaudeSubscription | Provider::ClaudeBedrock => Adapter::Claude,
            Provider::ChatGptSubscription => Adapter::Codex,
        }
    }

    fn package(self) -> &'static str {
        match self {
            Adapter::Claude => "@agentclientprotocol/claude-agent-acp/dist/index.js",
            Adapter::Codex => "@agentclientprotocol/codex-acp/dist/index.js",
        }
    }

    fn entry_env(self) -> &'static str {
        match self {
            Adapter::Claude => "LLMFR_CLAUDE_AGENT_ENTRY",
            Adapter::Codex => "LLMFR_CODEX_AGENT_ENTRY",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Adapter::Claude => "Claude",
            Adapter::Codex => "ChatGPT（Codex）",
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Adapter::Claude => "claude",
            Adapter::Codex => "codex",
        }
    }
}

/// アダプターの起動方法。通常は既定値。テストでは模擬アダプターを指定する。
#[derive(Clone, Debug)]
pub struct Launch {
    /// アダプターの JS ファイル。None なら環境変数または `npm root -g` から探す。
    pub entry: Option<PathBuf>,
    /// 起動前にログイン状態（サブスクか）を確認するか。
    pub check_login: bool,
}

impl Default for Launch {
    fn default() -> Self {
        Self { entry: None, check_login: true }
    }
}

static NPM_ROOT: OnceCell<PathBuf> = OnceCell::const_new();

async fn npm_root() -> Result<&'static PathBuf, String> {
    NPM_ROOT
        .get_or_try_init(|| async {
            let mut npm = Command::new("cmd.exe");
            hide_console(&mut npm);
            let output = timeout(
                Duration::from_secs(10),
                npm.args(["/d", "/c", "npm.cmd root -g"])
                    .stdin(Stdio::null())
                    .kill_on_drop(true)
                    .output(),
            )
            .await
            .map_err(|_| "npm のグローバルフォルダーの検索がタイムアウトしました。".to_owned())?
            .map_err(|_| "Node.js と npm を PATH から起動できません。".to_owned())?;
            if !output.status.success() {
                return Err("Node.js のグローバルパッケージのフォルダーを調べられません。".to_owned());
            }
            Ok(PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()))
        })
        .await
}

async fn adapter_entry(adapter: Adapter, launch: &Launch) -> Result<PathBuf, String> {
    let entry = if let Some(entry) = &launch.entry {
        entry.clone()
    } else if let Some(entry) = std::env::var_os(adapter.entry_env()) {
        PathBuf::from(entry)
    } else {
        npm_root().await?.join(adapter.package())
    };
    if !entry.is_absolute() || !entry.is_file() {
        return Err(format!(
            "{} の ACP アダプターが見つかりません。`npm install -g {}` で導入してください。",
            adapter.label(),
            adapter.package().split("/dist").next().unwrap_or("")
        ));
    }
    Ok(entry)
}

/// 起動と同時に作り、Drop で消す作業フォルダー。
fn make_root() -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!("llmfr-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("作業フォルダーを作成できません ({error})"))?;
    Ok(root)
}

/// プロセスを落としてからフォルダーを消す（Windows では使用中だと消せないので少し待つ）。
fn kill_and_cleanup(pid: Option<u32>, root: PathBuf) {
    std::thread::spawn(move || {
        #[cfg(windows)]
        if let Some(pid) = pid {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill.exe")
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .creation_flags(0x0800_0000)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        #[cfg(not(windows))]
        let _ = pid;
        for _ in 0..10 {
            if std::fs::remove_dir_all(&root).is_ok() || !root.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
}

/// Codex の app-server に渡す設定の上書き（`-c key=value`）。
/// 1 ファイルの命名だけに使うので、ユーザー個人の MCP サーバー・プラグイン・メモリ・フック・AGENTS.md は無効にする。
fn codex_overrides(user_servers: &[String]) -> Vec<String> {
    let mut overrides: Vec<String> = [
        "features.apps=false",
        "features.plugins=false",
        "features.memories=false",
        "features.hooks=false",
        "features.browser_use=false",
        "features.computer_use=false",
        "features.skill_search=false",
        "project_doc_max_bytes=0",
    ]
    .iter()
    .map(|item| (*item).to_owned())
    .collect();
    overrides.extend(user_servers.iter().map(|name| format!("mcp_servers.{name}.enabled=false")));
    overrides
}

/// `config.toml` に書かれた MCP サーバー名（`[mcp_servers.名前]`）を拾う。
fn user_mcp_servers(config_toml: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in config_toml.lines() {
        let Some(rest) = line.trim().strip_prefix("[mcp_servers.") else { continue };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if !name.is_empty() && name != "llmfr" && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".codex")))
}

/// 設定を上書きして `codex` を起動する `.cmd` ラッパーを作業フォルダーに作る。
fn write_codex_wrapper(root: &std::path::Path) -> Result<PathBuf, String> {
    // 名前の分かる（config.toml に書かれた）サーバーだけ無効にできる。
    let servers = codex_home()
        .and_then(|home| std::fs::read_to_string(home.join("config.toml")).ok())
        .map(|text| user_mcp_servers(&text))
        .unwrap_or_default();
    let target = std::env::var("CODEX_PATH").unwrap_or_else(|_| "codex".to_owned());
    let mut body = format!("@echo off\r\n\"{target}\" %*");
    for item in codex_overrides(&servers) {
        body.push_str(&format!(" -c \"{item}\""));
    }
    body.push_str("\r\n");
    let path = root.join("codex-isolated.cmd");
    if std::env::var_os("LLMFR_ACP_TRACE").is_some() {
        eprintln!("[codex wrapper] {}", body.replace("\r\n", " | "));
    }
    std::fs::write(&path, body).map_err(|error| format!("Codex 起動用ファイルを作成できません ({error})"))?;
    Ok(path)
}

/// セッション中に観測したこと。
#[derive(Default)]
pub(crate) struct Observed {
    pub models: Vec<String>,
    pub last_text: String,
    pub rejected: Vec<String>,
    /// tool_call 通知で知った、ツール呼び出し ID → 表示名（権限要求に名前が載らないアダプター向け）。
    tool_titles: std::collections::HashMap<String, String>,
}

impl Observed {
    fn add_model(&mut self, model: Option<&str>) {
        if let Some(model) = model.filter(|name| {
            !name.is_empty() && name.trim() == *name && name.len() <= 2048 && !name.chars().any(char::is_control)
        }) {
            if !self.models.iter().any(|current| current == model) {
                self.models.push(model.to_owned());
            }
        }
    }
}

/// モデルと推論強度を適用した結果（画面・履歴に出す実際の値の候補）。
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Applied {
    pub model: Option<String>,
    pub effort: Option<String>,
}

pub(crate) struct Connection {
    provider: Provider,
    adapter: Adapter,
    child: Child,
    pid: Option<u32>,
    input: Option<ChildStdin>,
    output: Lines<BufReader<ChildStdout>>,
    next_id: u64,
    root: PathBuf,
    session_count: u64,
    session: Option<String>,
    pub observed: Observed,
    trace: bool,
    cleaned: bool,
}

impl Connection {
    /// アダプターを起動し、`initialize` まで済ませる。
    pub async fn spawn(settings: &ConnectionSettings, launch: &Launch) -> Result<Self, String> {
        let adapter = Adapter::of(settings.provider);
        let entry = adapter_entry(adapter, launch).await?;
        let root = make_root()?;
        let trace = std::env::var_os("LLMFR_ACP_TRACE").is_some();
        let mut command = Command::new("node.exe");
        hide_console(&mut command);
        command.arg(&entry);
        apply_env(&mut command, settings, adapter);
        if adapter == Adapter::Codex {
            // ユーザーの Codex 設定（他の MCP サーバー・プラグイン・AGENTS.md）を持ち込まないよう、
            // app-server の起動引数に上書きを足すラッパーを CODEX_PATH に指定する。
            match write_codex_wrapper(&root) {
                Ok(wrapper) => {
                    command.env("CODEX_PATH", wrapper);
                }
                Err(error) => {
                    kill_and_cleanup(None, root);
                    return Err(error);
                }
            }
        }
        let mut child = match command
            .current_dir(&root)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if trace || cfg!(test) { Stdio::inherit() } else { Stdio::null() })
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                kill_and_cleanup(None, root);
                return Err(format!("{} のアダプターを起動できません ({error})。Node.js が PATH にあるか確認してください。", adapter.label()));
            }
        };
        let mut connection = Self {
            provider: settings.provider,
            adapter,
            pid: child.id(),
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().expect("piped stdout")).lines(),
            child,
            next_id: 0,
            root,
            session_count: 0,
            session: None,
            observed: Observed::default(),
            trace,
            cleaned: false,
        };
        let initialized = timeout(
            START_TIMEOUT,
            connection.request(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    // ファイル・ターミナルの能力は渡さない（LLM に操作させない）。
                    "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
                    "clientInfo": {"name": "llm-file-rename", "version": env!("CARGO_PKG_VERSION")}
                }),
            ),
        )
        .await
        .map_err(|_| "ACP アダプターの初期化がタイムアウトしました。".to_owned())
        .and_then(|result| result);
        let verified = initialized.and_then(|init| {
            if init["protocolVersion"] != 1
                || init["agentCapabilities"]["mcpCapabilities"]["http"] != true
                || init["agentCapabilities"]["promptCapabilities"]["image"] != true
            {
                Err("ACP v1・画像入力・HTTP MCP に対応したアダプターが必要です。".to_owned())
            } else {
                Ok(())
            }
        });
        if let Err(error) = verified {
            connection.shutdown().await;
            return Err(error);
        }
        Ok(connection)
    }

    pub fn adapter(&self) -> Adapter {
        self.adapter
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn trace(&self, direction: &str, text: &str) {
        if self.trace {
            let shown: String = text.chars().take(600).collect();
            eprintln!("[acp {direction}] {shown}");
        }
    }

    async fn send(&mut self, message: Value) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(&message).map_err(|error| error.to_string())?;
        self.trace("->", &String::from_utf8_lossy(&bytes));
        bytes.push(b'\n');
        let input = self.input.as_mut().ok_or("ACP アダプターとの接続が終了しています。")?;
        input
            .write_all(&bytes)
            .await
            .map_err(|error| format!("ACP アダプターに送信できませんでした ({error})"))?;
        input.flush().await.map_err(|error| error.to_string())
    }

    /// 要求を送り、同じ id の応答を待つ。待つ間の通知・アダプターからの要求も処理する。
    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        while let Some(line) = self.output.next_line().await.map_err(|error| error.to_string())? {
            self.trace("<-", &line);
            let message: Value = serde_json::from_str(&line)
                .map_err(|_| "ACP アダプターから不正なメッセージを受け取りました。".to_owned())?;
            if let Some(call) = message["method"].as_str() {
                if let Some(request_id) = message.get("id") {
                    self.respond_to_agent(request_id, call, &message["params"]).await?;
                } else if call == "session/update" {
                    self.observe(&message["params"]);
                }
                continue;
            }
            if message["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(result) = message.get("result") {
                return Ok(result.clone());
            }
            let code = message["error"]["code"].as_i64().unwrap_or(0);
            let detail = message["error"]["message"].as_str().unwrap_or_default();
            return Err(self.map_error(method, code, detail));
        }
        Err(format!("{} のアダプターが応答せずに終了しました。", self.adapter.label()))
    }

    fn map_error(&self, method: &str, code: i64, detail: &str) -> String {
        if self.provider == Provider::ClaudeBedrock {
            if code == -32000 {
                return "Bedrock の AWS SSO 認証に失敗しました。ターミナルで `aws sso login --profile <プロファイル名>` を実行してください。".into();
            }
            let lower = detail.to_ascii_lowercase();
            if code == 403
                || ["403", "accessdenied", "access denied", "explicit deny", "not authorized", "unauthorized"]
                    .iter()
                    .any(|needle| lower.contains(needle))
            {
                return "Bedrock からアクセスを拒否されました。モデル ID・リージョンの利用許可と、IAM の bedrock:InvokeModel 権限を確認してください。".into();
            }
        }
        if code == -32000 {
            return match self.adapter {
                Adapter::Claude => "Claude にサインインしてください: claude auth login".into(),
                Adapter::Codex => "ChatGPT アカウントでサインインしてください: codex login".into(),
            };
        }
        let detail: String = detail.chars().take(200).collect();
        format!("ACP の {method} が失敗しました（コード {code}）。{detail}")
    }

    fn observe(&mut self, params: &Value) {
        if self.session.as_deref() != params["sessionId"].as_str() {
            return;
        }
        let update = &params["update"];
        match update["sessionUpdate"].as_str() {
            Some("usage_update") => self.observed.add_model(update["_meta"]["_claude/model"].as_str()),
            Some("tool_call") => {
                if let Some(call_id) = update["toolCallId"].as_str() {
                    let raw = &update["rawInput"];
                    let title = match (raw["server"].as_str(), raw["tool"].as_str()) {
                        (Some(server), Some(tool)) => format!("mcp.{server}.{tool}"),
                        _ => update["title"].as_str().unwrap_or("").to_owned(),
                    };
                    self.observed.tool_titles.insert(call_id.to_owned(), title);
                }
            }
            Some("agent_message_chunk") => {
                if let Some(text) = update["content"]["text"].as_str() {
                    if self.observed.last_text.chars().count() < 600 {
                        self.observed.last_text.push_str(text);
                    }
                }
            }
            _ => {}
        }
    }

    /// 権限要求: 自分の MCP ツールだけ許可し、他はすべて拒否する。
    async fn respond_to_agent(&mut self, id: &Value, method: &str, params: &Value) -> Result<(), String> {
        if method != "session/request_permission" {
            return self
                .send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Unsupported client method"}}))
                .await;
        }
        let same_session = self.session.as_deref().is_some_and(|session| params["sessionId"] == session);
        let title = params["toolCall"]["title"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                let call_id = params["toolCall"]["toolCallId"].as_str()?;
                self.observed.tool_titles.get(call_id).cloned()
            })
            .unwrap_or_default();
        let allowed = same_session && is_own_tool(&title);
        if !allowed {
            let shown: String =
                if title.is_empty() { "不明なツール".to_owned() } else { title.chars().take(80).collect() };
            self.observed.rejected.push(shown);
        }
        let wanted: [&str; 2] = if allowed { ["allow_once", "allow_always"] } else { ["reject_once", "reject_always"] };
        let options = params["options"].as_array().map(Vec::as_slice).unwrap_or_default();
        let selected = wanted.iter().find_map(|kind| {
            options
                .iter()
                .find(|option| option["kind"] == *kind)
                .and_then(|option| option["optionId"].as_str())
        });
        let outcome = match selected {
            Some(option_id) => json!({"outcome": "selected", "optionId": option_id}),
            None => json!({"outcome": "cancelled"}),
        };
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}})).await
    }

    pub fn current_session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    /// 新しい空フォルダーで新規セッションを開く。`mcp` が None なら MCP サーバーなし（モデル一覧の取得用）。
    pub async fn new_session(
        &mut self,
        settings: &ConnectionSettings,
        mcp: Option<&ProposalEndpoint>,
    ) -> Result<Value, String> {
        self.session_count += 1;
        let directory = self.root.join(format!("s{}", self.session_count));
        std::fs::create_dir_all(&directory)
            .map_err(|error| format!("作業フォルダーを作成できません ({error})"))?;
        self.observed = Observed::default();
        let servers = match mcp {
            Some(endpoint) => json!([{
                "type": "http", "name": SERVER_NAME, "url": endpoint.url,
                "headers": [{"name": "Authorization", "value": endpoint.authorization}]
            }]),
            None => json!([]),
        };
        let mut params = json!({"cwd": directory, "mcpServers": servers});
        if self.adapter == Adapter::Claude {
            let mut options = json!({
                "tools": [], "allowedTools": [QUALIFIED_TOOL], "strictMcpConfig": true,
                "settingSources": [], "settings": {"disableAllHooks": true},
                "allowDangerouslySkipPermissions": false, "persistSession": false,
                "promptSuggestions": false, "maxTurns": 6
            });
            if self.provider == Provider::ClaudeBedrock {
                if let Some(model) = bedrock_model(settings) {
                    options["model"] = json!(model);
                }
            }
            params["_meta"] = json!({"claudeCode": {"options": options}});
        }
        let result = self.request("session/new", params).await?;
        let session_id = result["sessionId"]
            .as_str()
            .ok_or("ACP のセッション ID を受信できませんでした。")?
            .to_owned();
        self.session = Some(session_id);
        Ok(result)
    }

    async fn set_config(&mut self, config_id: &str, value: &str) -> Result<Value, String> {
        let session = self.session.clone().ok_or("セッションがありません。")?;
        self.request(
            "session/set_config_option",
            json!({"sessionId": session, "configId": config_id, "value": value}),
        )
        .await
    }

    /// 設定のモデル・推論強度をセッションに適用する。応答で適用を確認できなければエラー。
    pub async fn apply_selection(&mut self, settings: &ConnectionSettings, created: &Value) -> Result<Applied, String> {
        match self.adapter {
            Adapter::Claude => self.apply_claude(settings, created).await,
            Adapter::Codex => self.apply_codex(settings, created).await,
        }
    }

    async fn apply_claude(&mut self, settings: &ConnectionSettings, created: &Value) -> Result<Applied, String> {
        let mut applied = Applied::default();
        if self.provider == Provider::ClaudeBedrock {
            // モデルは起動時の環境変数（ANTHROPIC_MODEL）で決まる。
            applied.model = bedrock_model(settings);
        } else {
            let selected = settings.model.as_deref().filter(|m| !m.is_empty());
            match selected {
                Some(model) if option_value(created, "model") != Some(model) => {
                    let response = self.set_config("model", model).await.map_err(|error| {
                        format!("モデル「{model}」を設定できませんでした。{error}")
                    })?;
                    if option_value(&response, "model") != Some(model) {
                        return Err(format!("モデル「{model}」を適用できたか確認できませんでした。"));
                    }
                    applied.model = Some(model.to_owned());
                }
                Some(model) => applied.model = Some(model.to_owned()),
                None => applied.model = option_value(created, "model").map(str::to_owned),
            }
        }
        if let Some(effort) = settings.effort.as_deref().filter(|e| !e.is_empty()) {
            // モデルを変えると強度の選択肢も変わるので、モデル → 強度の順に設定する。
            let response = self.set_config("effort", effort).await.map_err(|error| {
                format!("推論強度「{effort}」を設定できませんでした。{error}")
            })?;
            if option_value(&response, "effort") != Some(effort) {
                let choices: Vec<String> = option_values(&response, "effort")
                    .into_iter()
                    .filter(|value| value != "default")
                    .collect();
                return Err(if choices.is_empty() {
                    format!("このモデルでは推論強度「{effort}」を設定できません。")
                } else {
                    format!("このモデルでは推論強度「{effort}」を選べません（選べる強度: {}）。", choices.join("、"))
                });
            }
            applied.effort = Some(effort.to_owned());
        }
        Ok(applied)
    }

    async fn apply_codex(&mut self, settings: &ConnectionSettings, created: &Value) -> Result<Applied, String> {
        // 読み取り専用で使う。
        let response = self
            .set_config("mode", "read-only")
            .await
            .map_err(|error| format!("Codex のモードを読み取り専用にできませんでした。{error}"))?;
        if option_value(&response, "mode") != Some("read-only") {
            return Err("Codex のモードを読み取り専用にできたか確認できませんでした。".into());
        }
        let current_id = created["models"]["currentModelId"].as_str().unwrap_or("");
        let (current_base, current_effort) = split_model_id(current_id);
        let model = settings.model.as_deref().filter(|m| !m.is_empty());
        let effort = settings.effort.as_deref().filter(|e| !e.is_empty());
        let session = self.session.clone().ok_or("セッションがありません。")?;
        let mut applied = Applied {
            model: Some(model.unwrap_or(current_base)).filter(|m| !m.is_empty()).map(str::to_owned),
            effort: current_effort.map(str::to_owned),
        };
        match (model, effort) {
            (None, None) => {}
            (_, Some(effort)) => {
                let base = model.unwrap_or(current_base);
                if base.is_empty() {
                    return Err("Codex の既定モデルを特定できず、推論強度を設定できません。モデルを選んでください。".into());
                }
                let model_id = format!("{base}[{effort}]");
                self.request("session/set_model", json!({"sessionId": session, "modelId": model_id}))
                    .await
                    .map_err(|error| format!("モデル「{base}」・推論強度「{effort}」を設定できませんでした。{error}"))?;
                applied.model = Some(base.to_owned());
                applied.effort = Some(effort.to_owned());
            }
            (Some(model), None) => {
                let response = self
                    .set_config("model", model)
                    .await
                    .map_err(|error| format!("モデル「{model}」を設定できませんでした。{error}"))?;
                if option_value(&response, "model") != Some(model) && find_option(&response, "model").is_some() {
                    return Err(format!("モデル「{model}」を適用できたか確認できませんでした。"));
                }
                applied.model = Some(model.to_owned());
            }
        }
        Ok(applied)
    }

    /// プロンプト（テキスト + PNG 画像）を送り、ターン終了まで待つ。戻り値は stopReason。
    pub async fn prompt(&mut self, text: &str, images: &[Vec<u8>]) -> Result<String, String> {
        let session = self.session.clone().ok_or("セッションがありません。")?;
        let mut content = vec![json!({"type": "text", "text": text})];
        for image in images {
            content.push(json!({"type": "image", "mimeType": "image/png", "data": STANDARD.encode(image)}));
        }
        let response = self
            .request("session/prompt", json!({"sessionId": session, "prompt": content}))
            .await?;
        Ok(response["stopReason"].as_str().unwrap_or("").to_owned())
    }

    /// 進行中のターンの中止を依頼する（応答は待たない）。
    pub async fn cancel_turn(&mut self) {
        if let Some(session) = self.session.clone() {
            let _ = timeout(
                Duration::from_millis(300),
                self.send(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}})),
            )
            .await;
        }
    }

    pub async fn shutdown(mut self) {
        self.cancel_turn().await;
        self.input.take();
        if timeout(Duration::from_millis(800), self.child.wait()).await.is_err() {
            kill_and_cleanup(self.pid, self.root.clone());
            let _ = self.child.kill().await;
        } else {
            kill_and_cleanup(None, self.root.clone());
        }
        self.cleaned = true;
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if !self.cleaned {
            kill_and_cleanup(self.pid, self.root.clone());
        }
    }
}

/// 権限要求のツール名が、自分の MCP ツールか。
fn is_own_tool(title: &str) -> bool {
    title == QUALIFIED_TOOL || (title.contains(TOOL_NAME) && title.contains(SERVER_NAME))
}

/// Bedrock で使うモデル ID（設定の選択 → 登録の先頭）。
pub(crate) fn bedrock_model(settings: &ConnectionSettings) -> Option<String> {
    settings
        .model
        .clone()
        .filter(|m| !m.is_empty())
        .or_else(|| settings.bedrock.model_ids.iter().find(|id| !id.trim().is_empty()).cloned())
}

/// 子プロセスの環境変数を整える。**サブスク接続で API 料金が発生しないようにする要**。
fn apply_env(command: &mut Command, settings: &ConnectionSettings, adapter: Adapter) {
    command.env("LLMFR_ADAPTER_KIND", adapter.kind());
    match settings.provider {
        Provider::ClaudeSubscription => {
            for variable in CLAUDE_REMOVED_ENV {
                command.env_remove(variable);
            }
            // 環境変数で別のモデルに固定されないようにする（モデルは ACP の設定で選ぶ）。
            for variable in [
                "ANTHROPIC_MODEL",
                "ANTHROPIC_SMALL_FAST_MODEL",
                "ANTHROPIC_DEFAULT_OPUS_MODEL",
                "ANTHROPIC_DEFAULT_SONNET_MODEL",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL",
            ] {
                command.env_remove(variable);
            }
        }
        Provider::ChatGptSubscription => {
            for variable in CODEX_REMOVED_ENV {
                command.env_remove(variable);
            }
        }
        Provider::ClaudeBedrock => {
            for variable in CLAUDE_REMOVED_ENV.iter().chain(AWS_REMOVED_ENV) {
                command.env_remove(variable);
            }
            let bedrock = &settings.bedrock;
            command.env("AWS_EC2_METADATA_DISABLED", "true");
            command.env("CLAUDE_CODE_USE_BEDROCK", "1");
            command.env("AWS_PROFILE", &bedrock.profile);
            command.env("AWS_DEFAULT_PROFILE", &bedrock.profile);
            command.env("AWS_REGION", &bedrock.region);
            command.env("AWS_DEFAULT_REGION", &bedrock.region);
            if let Some(model) = bedrock_model(settings) {
                command.env("ANTHROPIC_MODEL", model);
            }
            if !bedrock.small_fast_model_id.trim().is_empty() {
                command.env("ANTHROPIC_SMALL_FAST_MODEL", &bedrock.small_fast_model_id);
                command.env("ANTHROPIC_DEFAULT_HAIKU_MODEL", &bedrock.small_fast_model_id);
            }
        }
    }
    command.env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
    command.env("DISABLE_TELEMETRY", "1");
    let mut no_proxy = std::env::var("NO_PROXY").unwrap_or_default();
    if !no_proxy.is_empty() {
        no_proxy.push(',');
    }
    no_proxy.push_str("127.0.0.1,localhost");
    command.env("NO_PROXY", no_proxy);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_user_mcp_server_names_for_disabling() {
        let toml = "model = \"x\"
[mcp_servers.playwright]
command = \"npx\"
[mcp_servers.node_repl.env]
A = \"1\"
[mcp_servers.claude-code]
";
        assert_eq!(user_mcp_servers(toml), vec!["playwright", "node_repl", "claude-code"]);
        let overrides = codex_overrides(&["playwright".into()]);
        assert!(overrides.contains(&"mcp_servers.playwright.enabled=false".to_owned()));
        assert!(overrides.contains(&"project_doc_max_bytes=0".to_owned()));
    }

    #[test]
    fn only_own_tool_is_allowed() {
        assert!(is_own_tool("mcp__llmfr__propose_filename"));
        assert!(is_own_tool("llmfr.propose_filename"));
        assert!(!is_own_tool("Bash"));
        assert!(!is_own_tool("Read /etc/passwd"));
        assert!(!is_own_tool(""));
    }
}
