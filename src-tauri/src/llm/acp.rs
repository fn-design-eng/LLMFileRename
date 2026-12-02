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
    codexhome,
    login::{hide_console, AWS_REMOVED_ENV, CLAUDE_REMOVED_ENV, CODEX_REMOVED_ENV},
    mcp::{
        ProposalEndpoint, PAGE_TOOL, QUALIFIED_PAGE_TOOL, QUALIFIED_REGION_TOOL, QUALIFIED_TOOL, REGION_TOOL,
        SERVER_NAME, TOOL_NAME,
    },
    models::{find_option, option_value, option_values, split_model_id},
};
use crate::model::{ConnectionSettings, Provider, TokenUsage};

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
    /// テスト用: 専用 CODEX_HOME をこの場所にし、実際の Codex とのログイン同期は行わない。
    pub codex_home: Option<PathBuf>,
}

impl Default for Launch {
    fn default() -> Self {
        Self { entry: None, check_login: true, codex_home: None }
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

/// Claude Code は会話を記録しない設定（`persistSession: false`）でも、作業フォルダーごとに
/// `~/.claude/projects/` に空のフォルダーを作るので、本アプリの作業フォルダーの分を消す。
/// 中身のあるフォルダーは消さない（`remove_dir` は空のフォルダーしか消せない）。
fn remove_empty_claude_projects() {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".claude")));
    let Some(projects) = config.map(|dir| dir.join("projects")) else { return };
    let prefix = claude_project_name(&std::env::temp_dir().join("llmfr-"));
    let Ok(entries) = std::fs::read_dir(&projects) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) && !is_link(&entry.path()) {
            remove_empty_dirs(&entry.path());
        }
    }
}

/// リンク（シンボリックリンク・ジャンクションなど、再解析ポイント）か。調べられなければリンクとみなす。
fn is_link(path: &std::path::Path) -> bool {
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

/// 空のフォルダーだけを下から消す（中に `memory` などの空のフォルダーができるため）。
/// ファイルが 1 つでもあれば、そのフォルダーは消さない。リンクの先はたどらない。
fn remove_empty_dirs(dir: &std::path::Path) {
    if is_link(dir) {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) && !is_link(&path) {
                remove_empty_dirs(&path);
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// Claude Code が `~/.claude/projects/` に作るフォルダー名（英数字以外を `-` にしたもの）。
fn claude_project_name(path: &std::path::Path) -> String {
    path.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// 起動と同時に作り、Drop で消す作業フォルダー。
fn make_root() -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!("llmfr-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("作業フォルダーを作成できません ({error})"))?;
    Ok(root)
}

/// プロセスを落としてからフォルダーを消す（Windows では使用中だと消せないので少し待つ）。
/// `lease`（Codex 用フォルダーの使用）は、プロセスが止まってから手放す。
fn kill_and_cleanup(pid: Option<u32>, root: PathBuf, lease: Option<codexhome::Lease>, claude: bool) {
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
        // プロセスが止まってから、更新されたログイン情報を通常の Codex へ戻し、会話の記録を消す。
        drop(lease);
        if claude {
            remove_empty_claude_projects();
        }
        for _ in 0..10 {
            if std::fs::remove_dir_all(&root).is_ok() || !root.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
}

/// セッション中に観測したこと。
#[derive(Default)]
pub(crate) struct Observed {
    pub models: Vec<String>,
    pub last_text: String,
    pub rejected: Vec<String>,
    /// 直前のターンでアダプターが報告したトークン使用量（モデルごと。金額はまだ入れない）。
    pub usage: Vec<TokenUsage>,
    /// tool_call 通知で知った、ツール呼び出し ID → 表示名（権限要求に名前が載らないアダプター向け）。
    /// tool_call 通知で分かった、呼び出しごとのツールの情報（権限要求の判定用）。
    tool_titles: std::collections::HashMap<String, ToolSeen>,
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
    /// 専用 CODEX_HOME の使用中カウントを持っているか（終了時に解放する）。
    /// Codex 用フォルダーの使用（Codex のときだけ）。手放すと使用数が減る。
    lease: Option<codexhome::Lease>,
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
        // Codex は専用の CODEX_HOME で動かす（ユーザーの MCP・プラグイン・AGENTS.md を読み込ませない）。
        let mut lease: Option<codexhome::Lease> = None;
        if adapter == Adapter::Codex {
            let home = match &launch.codex_home {
                Some(home) => codexhome::prepare_test_home(home),
                None => codexhome::Lease::acquire().map(|acquired| {
                    let home = acquired.home().to_path_buf();
                    lease = Some(acquired);
                    home
                }),
            };
            match home {
                Ok(home) => {
                    command.env("CODEX_HOME", home);
                    // アダプター同梱の codex は MCP ツールの実行に必要な code-mode ホストを欠くことがあるため、
                    // PATH 上の（導入済みの）codex を使う。
                    if std::env::var_os("CODEX_PATH").is_none() {
                        command.env("CODEX_PATH", "codex");
                    }
                }
                Err(error) => {
                    kill_and_cleanup(None, root, None, false);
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
                kill_and_cleanup(None, root, lease, adapter == Adapter::Claude);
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
            lease,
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
            // MCP の Bearer トークンを出さない
            let masked = mask_bearer(text);
            let shown: String = masked.chars().take(600).collect();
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
                    self.observed.tool_titles.insert(call_id.to_owned(), ToolSeen::from_call(update));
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
        // ツールの識別: 要求の rawInput（サーバー名・ツール名）→ 同じ呼び出しの tool_call 通知 → 表示名、の順に見る。
        let request = ToolSeen::from_call(&params["toolCall"]);
        let observed = params["toolCall"]["toolCallId"]
            .as_str()
            .and_then(|call_id| self.observed.tool_titles.get(call_id).cloned());
        // ツール名（要求 → 同じ呼び出しの tool_call 通知）を優先し、分からないときだけ表示名で判定する。
        // 表示名は、実行系（コマンド・ファイル操作など）の呼び出しでは LLM が中身を決められるので使わない。
        // 許可するのは、アダプターが付けたツール名（rawInput の server/tool・Claude のツール名）が
        // 自分のツールで、要求と通知で食い違わず、実行系・ファイル操作の印も無いときだけ。
        // 表示名（title）は LLM が中身を決められることがあるので、判定には使わない（拒否の表示にだけ使う）。
        let observed_name = observed.as_ref().and_then(|o| o.name.clone());
        let consistent = match (&request.name, &observed_name) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        let identified = request.name.clone().or(observed_name);
        let harmless = request.harmless() && observed.as_ref().is_none_or(ToolSeen::harmless);
        let shown_title = request.title.clone().or_else(|| observed.and_then(|o| o.title)).unwrap_or_default();
        let title = identified.clone().unwrap_or(shown_title);
        let allowed = same_session && consistent && harmless && identified.as_deref().is_some_and(is_own_tool);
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
                "tools": [], "allowedTools": [QUALIFIED_TOOL, QUALIFIED_REGION_TOOL, QUALIFIED_PAGE_TOOL], "strictMcpConfig": true,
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
            if let Some(model) = selected {
                if !option_values(created, "model").iter().any(|value| value == model) {
                    return Err(model_gone(model));
                }
            }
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
                    format!("選択中の推論強度「{effort}」は、このモデルでは設定できません。接続設定で推論強度を選び直してください。")
                } else {
                    format!(
                        "選択中の推論強度「{effort}」は、このモデルでは選べなくなっています（選べる強度: {}）。接続設定で推論強度を選び直してください。",
                        choices.join("、")
                    )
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
        // 保存済みの一覧で選んだモデル・強度が、アダプター側に残っているか確認する。
        if let Some(model) = model {
            let in_models = created["models"]["availableModels"]
                .as_array()
                .is_some_and(|list| list.iter().any(|m| m["modelId"].as_str().is_some_and(|id| split_model_id(id).0 == model)));
            if !in_models && !option_values(created, "model").iter().any(|value| value == model) {
                return Err(model_gone(model));
            }
        }
        if let Some(effort) = effort {
            let base = model.unwrap_or(current_base);
            let efforts: Vec<&str> = created["models"]["availableModels"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|m| m["modelId"].as_str())
                        .map(split_model_id)
                        .filter(|(b, _)| *b == base)
                        .filter_map(|(_, e)| e)
                        .collect()
                })
                .unwrap_or_default();
            if !efforts.is_empty() && !efforts.contains(&effort) {
                return Err(format!(
                    "選択中の推論強度「{effort}」は、モデル「{base}」では選べなくなっています（選べる強度: {}）。接続設定で推論強度を選び直してください。",
                    efforts.join("、")
                ));
            }
        }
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
                // 強度は最初のモデルのものなので、別のモデルに変えたときは分からない（表示しない）。
                if model != current_base {
                    applied.effort = None;
                }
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
        self.observed.usage.clear();
        let response = self
            .request("session/prompt", json!({"sessionId": session, "prompt": content}))
            .await?;
        self.observed.usage = prompt_usage(&response);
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
        self.cleaned = true;
        let claude = self.adapter == Adapter::Claude;
        if timeout(Duration::from_millis(800), self.child.wait()).await.is_err() {
            kill_and_cleanup(self.pid, self.root.clone(), self.lease.take(), claude);
            let _ = self.child.kill().await;
        } else {
            kill_and_cleanup(None, self.root.clone(), self.lease.take(), claude);
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // 終了の途中で中止された場合（Lease が残っている）も、プロセスを止めてから手放す。
        if !self.cleaned || self.lease.is_some() {
            kill_and_cleanup(self.pid, self.root.clone(), self.lease.take(), self.adapter == Adapter::Claude);
        }
    }
}

/// `session/prompt` の応答からトークン使用量を読む（モデルごと）。
///
/// どちらのアダプターも `_meta.quota.model_usage`（モデルごとの内訳。Claude はサブエージェント・内部処理も
/// 含む）を返すので、それを優先する。無ければ `usage`（モデル名なし）を使う。入力はキャッシュ分を除いた数。
/// キャッシュ作成の名前は Claude が `cachedWriteTokens`、Codex が `cacheWriteInputTokens`。
pub(crate) fn prompt_usage(response: &Value) -> Vec<TokenUsage> {
    let count = |v: &Value, keys: &[&str]| keys.iter().find_map(|k| v[*k].as_u64()).unwrap_or(0);
    let read = |model: &str, v: &Value| TokenUsage {
        model: model.chars().take(200).filter(|c| !c.is_control()).collect(),
        calls: 1,
        input_tokens: count(v, &["inputTokens"]),
        output_tokens: count(v, &["outputTokens"]),
        cache_write_tokens: count(v, &["cachedWriteTokens", "cacheWriteInputTokens"]),
        cache_read_tokens: count(v, &["cachedReadTokens", "cachedInputTokens"]),
        usd: None,
        api_equivalent: true,
    };
    let used = |u: &TokenUsage| u.input_tokens + u.output_tokens + u.cache_read_tokens + u.cache_write_tokens > 0;
    let rows: Vec<TokenUsage> = response["_meta"]["quota"]["model_usage"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| Some(read(row["model"].as_str()?, &row["token_count"])))
                .filter(used)
                .collect()
        })
        .unwrap_or_default();
    if !rows.is_empty() {
        return rows;
    }
    let total = read("", &response["usage"]);
    if used(&total) {
        vec![total]
    } else {
        Vec::new()
    }
}

/// 保存済みの一覧にあったモデルが、アダプター側で無くなっているときのエラー（main 側はこの書き出しで判別する）。
fn model_gone(model: &str) -> String {
    format!("選択中のモデル「{model}」はこの接続先で使えなくなっています。接続設定で「モデル一覧を取得」してから選び直してください。")
}

/// 権限要求のツール名が、自分の MCP ツールか。
/// トレース用: `Bearer <トークン>` のトークン部分を伏せる。
fn mask_bearer(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("Bearer ") {
        let (head, tail) = rest.split_at(at + "Bearer ".len());
        out.push_str(head);
        out.push_str("***");
        let end = tail.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// 表示名の部分一致では判定しない（別の操作の説明に同じ語が含まれても許可しないように）。
/// Claude は `mcp__llmfr__propose_filename`、Codex はツール呼び出しの rawInput から作る
/// `mcp.llmfr.propose_filename`（と `llmfr.propose_filename`・`llmfr/propose_filename`）と完全に一致するときだけ許可する。
/// 呼び出しごとのツールの情報。
#[derive(Clone, Debug, Default)]
struct ToolSeen {
    /// アダプターが付けたツール名（`rawInput` の server/tool、`_meta.claudeCode.toolName`）。
    name: Option<String>,
    /// 表示名。
    title: Option<String>,
    /// 種類（`execute`・`edit` など。MCP のツールは `other`）。
    kind: Option<String>,
    /// 引数にコマンド・パス・URL があるか（実行系・ファイル操作のツールの印）。
    operates: bool,
    /// ツール名を Claude のツール名（`_meta.claudeCode.toolName`）から取ったか。
    from_claude: bool,
}

impl ToolSeen {
    fn from_call(call: &Value) -> Self {
        let raw = &call["rawInput"];
        let from_raw = match (raw["server"].as_str(), raw["tool"].as_str()) {
            (Some(server), Some(tool)) => Some(format!("mcp.{server}.{tool}")),
            _ => None,
        };
        let from_claude = from_raw.is_none() && call["_meta"]["claudeCode"]["toolName"].is_string();
        let name = from_raw.or_else(|| call["_meta"]["claudeCode"]["toolName"].as_str().map(str::to_owned));
        let operates = ["command", "cmd", "file_path", "path", "url", "old_string", "content"]
            .iter()
            .any(|key| !raw[*key].is_null());
        Self {
            name,
            title: call["title"].as_str().map(str::to_owned),
            kind: call["kind"].as_str().map(str::to_owned),
            operates,
            from_claude,
        }
    }

    /// 実行系・ファイル操作の印が無いか。Claude は MCP のツールを `other` で知らせるので、
    /// Claude のツール名なのに種類が実行系などなら食い違いとみなす
    /// （Codex は MCP のツールも `execute` で知らせるので、種類では判定しない）。
    fn harmless(&self) -> bool {
        !self.operates && (!self.from_claude || self.kind.as_deref().is_none_or(|kind| kind == "other"))
    }
}

fn is_own_tool(title: &str) -> bool {
    title == QUALIFIED_TOOL
        || title == QUALIFIED_REGION_TOOL
        || title == QUALIFIED_PAGE_TOOL
        || [TOOL_NAME, REGION_TOOL, PAGE_TOOL].iter().any(|tool| {
            title == format!("mcp.{SERVER_NAME}.{tool}")
                || title == format!("{SERVER_NAME}.{tool}")
                || title == format!("{SERVER_NAME}/{tool}")
        })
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
    #[test]
    fn trace_masks_token_and_permission_is_exact() {
        let text = r#"{"headers":[{"name":"Authorization","value":"Bearer 0f1e2d3c-aaaa-bbbb"}],"x":1}"#;
        let masked = super::mask_bearer(text);
        assert!(!masked.contains("0f1e2d3c"), "{masked}");
        assert!(masked.contains(r#""value":"Bearer ***"}"#), "{masked}");
        assert!(super::is_own_tool("mcp__llmfr__propose_filename"));
        assert!(super::is_own_tool("mcp.llmfr.propose_filename"));
        assert!(!super::is_own_tool("Run llmfr propose_filename then rm -rf"));
        assert!(!super::is_own_tool("mcp__llmfr__propose_filename_and_more"));
        assert!(super::is_own_tool("mcp__llmfr__view_region"));
        assert!(super::is_own_tool("mcp.llmfr.view_region"));
        assert!(super::is_own_tool("mcp__llmfr__view_page"));
        assert!(!super::is_own_tool("mcp__llmfr__view_pages"));
        assert!(!super::is_own_tool("mcp__other__view_region"));
    }

    use super::*;

    #[test]
    fn prompt_usage_reads_both_adapters() {
        // Claude: モデルごとの内訳（[1m] 付きの名前のまま。単価を引くときに外す）。
        let claude = json!({"stopReason": "end_turn",
            "usage": {"inputTokens": 10, "outputTokens": 5, "cachedReadTokens": 100, "cachedWriteTokens": 20},
            "_meta": {"quota": {"model_usage": [
                {"model": "claude-opus-5-5[1m]", "token_count": {"inputTokens": 10, "outputTokens": 5, "cachedInputTokens": 100, "cachedWriteTokens": 20}},
                {"model": "claude-haiku-5-5", "token_count": {"inputTokens": 3, "outputTokens": 1}},
                {"model": "idle", "token_count": {"inputTokens": 0}}
            ]}}});
        let rows = prompt_usage(&claude);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].model, "claude-opus-5-5[1m]");
        assert_eq!((rows[0].input_tokens, rows[0].output_tokens, rows[0].cache_read_tokens, rows[0].cache_write_tokens), (10, 5, 100, 20));
        assert!(rows[0].api_equivalent && rows[0].usd.is_none());
        // Codex: キャッシュ作成の名前が違う。
        let codex = json!({"_meta": {"quota": {"model_usage": [
            {"model": "gpt-x", "token_count": {"inputTokens": 7, "cachedInputTokens": 9, "cacheWriteInputTokens": 2, "outputTokens": 4}}
        ]}}});
        let rows = prompt_usage(&codex);
        assert_eq!((rows[0].cache_read_tokens, rows[0].cache_write_tokens), (9, 2));
        // 内訳が無ければ usage（モデル名なし）。何も無ければ空。
        let plain = json!({"usage": {"inputTokens": 1, "outputTokens": 2}});
        assert_eq!(prompt_usage(&plain)[0].model, "");
        assert!(prompt_usage(&json!({"stopReason": "end_turn"})).is_empty());
    }

    #[test]
    fn removes_only_empty_folders() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("a");
        std::fs::create_dir_all(empty.join("memory")).unwrap();
        let used = dir.path().join("b");
        std::fs::create_dir_all(used.join("memory")).unwrap();
        std::fs::write(used.join("memory").join("x.md"), "x").unwrap();
        super::remove_empty_dirs(&empty);
        super::remove_empty_dirs(&used);
        assert!(!empty.exists());
        assert!(used.join("memory").join("x.md").is_file());
    }

    #[test]
    fn claude_project_folder_names() {
        assert_eq!(
            super::claude_project_name(std::path::Path::new(r"C:\Users\user1\AppData\Local\Temp\llmfr-")),
            "C--Users-user1-AppData-Local-Temp-llmfr-"
        );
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
