//! Amazon Bedrock を Rust から直接呼ぶ（bedrock-runtime の InvokeModel）。Node.js・アダプターは使わない。
//!
//! 認証: AWS CLI（`aws configure export-credentials`）でプロファイル（SSO など）の一時的な認証情報を取り出し、
//! SigV4 で署名する。ログイン（`aws sso login`）は利用者が AWS CLI で行う。
//! 認証情報はメモリーにだけ置き、ログ・エラー・テストの出力に出さない。
//!
//! LLM に渡すツールは `propose_filename`・`view_page`・`view_region` だけで、名前の完全一致で実行する
//! （それ以外の呼び出しはエラーとして返す）。ファイル操作・コマンド実行の手段は渡さない。

use std::{
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::{json, Map, Value};

use super::login::{run_exe_raw, AWS_REMOVED_ENV};
use super::models::bedrock_model;
use super::tools::{self, PAGE_TOOL, REGION_TOOL, TOOL_NAME};
use super::{not_registered, pricing, ProposalInput, RawProposal};
use crate::model::{ConnectionSettings, Provider, TokenUsage};

/// InvokeModel の本文に入れる API の版（Bedrock の全 Claude モデルで使える値）。
const ANTHROPIC_VERSION: &str = "bedrock-2023-05-31";
/// 1 回の応答の上限（考える量を含む）。命名案は短いが、推論強度を上げると考える量が増える。
const MAX_TOKENS: u32 = 16_000;
/// 選べる推論強度（モデルによって使えないものがある。使えなければ Bedrock がエラーを返す）。
pub(crate) const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
/// 認証情報の残り時間がこれより短ければ取り直す。
const REFRESH_MARGIN: Duration = Duration::from_secs(5 * 60);
/// 有効期限の分からない認証情報を使い続ける時間。
const UNKNOWN_EXPIRY_TTL: Duration = Duration::from_secs(15 * 60);

/// AWS の一時的な認証情報。Debug でも中身を出さない。
#[derive(Clone)]
pub(crate) struct AwsCredentials {
    access_key_id: String,
    secret_access_key: String,
    session_token: Option<String>,
    /// これを過ぎたら取り直す時刻。
    renew_at: Instant,
}

impl std::fmt::Debug for AwsCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AwsCredentials(**redacted**)")
    }
}

struct Cached {
    profile: String,
    credentials: AwsCredentials,
}

static CACHE: tokio::sync::Mutex<Option<Cached>> = tokio::sync::Mutex::const_new(None);

/// プロファイルの認証情報（期限が近くなければ前回の値）。`refresh` で必ず取り直す。
pub(crate) async fn credentials(profile: &str, refresh: bool) -> Result<AwsCredentials, String> {
    let profile = profile.trim();
    let mut cache = CACHE.lock().await;
    if !refresh {
        if let Some(cached) = cache.as_ref() {
            if cached.profile == profile && Instant::now() < cached.credentials.renew_at {
                return Ok(cached.credentials.clone());
            }
        }
    }
    *cache = None;
    if !valid_profile(profile) {
        return Err("AWS プロファイル名に使えない文字が含まれています。".into());
    }
    // シェルを通さず aws.exe を直接起動する（プロファイル名は 1 つの引数として渡る）。
    let output = run_exe_raw(
        "aws",
        &["configure", "export-credentials", "--profile", profile, "--format", "process"],
        AWS_REMOVED_ENV,
        &[("AWS_EC2_METADATA_DISABLED", "true")],
    )
    .await
    .map_err(|_| "AWS CLI を実行できません。AWS CLI v2 がインストールされ、PATH に入っているか確認してください。".to_owned())?;
    if !output.success {
        return Err(credentials_error(profile, &output.stderr));
    }
    // 標準出力には秘密の値が入るため、エラー文には決して含めない。
    let credentials = parse_credentials(&output.stdout, SystemTime::now())
        .ok_or("AWS CLI から認証情報を読み取れませんでした。AWS CLI v2 に更新してください。")?;
    *cache = Some(Cached { profile: profile.to_owned(), credentials: credentials.clone() });
    Ok(credentials)
}

/// `export-credentials --format process` の出力（JSON）を読む。
fn parse_credentials(stdout: &str, now: SystemTime) -> Option<AwsCredentials> {
    let value: Value = serde_json::from_str(stdout.trim()).ok()?;
    let access_key_id = value["AccessKeyId"].as_str().filter(|s| !s.is_empty())?.to_owned();
    let secret_access_key = value["SecretAccessKey"].as_str().filter(|s| !s.is_empty())?.to_owned();
    let session_token = value["SessionToken"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let remaining = value["Expiration"]
        .as_str()
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .map(|expires| {
            let expires = SystemTime::from(expires.with_timezone(&chrono::Utc));
            expires.duration_since(now).unwrap_or_default().saturating_sub(REFRESH_MARGIN)
        })
        .unwrap_or(UNKNOWN_EXPIRY_TTL);
    Some(AwsCredentials { access_key_id, secret_access_key, session_token, renew_at: Instant::now() + remaining })
}

/// 認証情報を取り出せなかったときの案内（AWS CLI の標準エラーから判断する）。
fn credentials_error(profile: &str, stderr: &str) -> String {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("is not recognized") || lower.contains("command not found") {
        "AWS CLI が見つかりません。AWS CLI v2 をインストールしてください。".into()
    } else if lower.contains("invalid choice") {
        "AWS CLI が古いため認証情報を取り出せません。AWS CLI v2 に更新してください。".into()
    } else if lower.contains("could not be found") {
        format!("AWS プロファイル「{profile}」が見つかりません。設定を確認してください。")
    } else if lower.contains("sso") || lower.contains("expired") || lower.contains("token") {
        format!("AWS SSO のログインが必要です。ターミナルで `aws sso login --profile {profile}` を実行してください。")
    } else {
        // AWS CLI の出力は判断にだけ使い、画面・ログには出さない。
        "AWS の認証情報を取得できませんでした。プロファイルとログイン状態を確認してください（ターミナルで aws sts get-caller-identity --profile <プロファイル名> を実行すると理由が分かります）。".into()
    }
}

/// プロファイル名（AWS CLI の引数になる）。英数字と ._-+@=,/ だけ、`-` で始まる名前は受け付けない。
pub(crate) fn valid_profile(profile: &str) -> bool {
    !profile.is_empty()
        && profile.len() <= 128
        && !profile.starts_with('-')
        && profile.chars().all(|c| c.is_ascii_alphanumeric() || "._-+@=,/".contains(c))
}

/// URL のパスに入れるときに残す文字（それ以外は % で書く。ARN の `:`・`/` も含む）。
const PATH_KEEP: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

fn invoke_url(region: &str, model_id: &str) -> String {
    let model = utf8_percent_encode(model_id, PATH_KEEP);
    format!("https://bedrock-runtime.{region}.amazonaws.com/model/{model}/invoke")
}

/// リージョンは URL のホスト名に入るので、英小文字・数字・`-` だけを受け付ける。
pub(crate) fn valid_region(region: &str) -> bool {
    !region.is_empty() && region.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// SigV4 の署名ヘッダーを作る。
fn sign(credentials: &AwsCredentials, region: &str, url: &str, body: &[u8]) -> Result<Vec<(String, String)>, String> {
    use aws_sigv4::http_request::{sign, SignableBody, SignableRequest, SigningSettings};
    use aws_sigv4::sign::v4;

    let identity = aws_credential_types::Credentials::new(
        &credentials.access_key_id,
        &credentials.secret_access_key,
        credentials.session_token.clone(),
        None,
        "llmfr",
    )
    .into();
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(region)
        .name("bedrock")
        .time(SystemTime::now())
        .settings(SigningSettings::default())
        .build()
        .map_err(|error| format!("Bedrock への要求に署名できませんでした ({error})"))?
        .into();
    let headers = [("content-type", "application/json"), ("accept", "application/json")];
    let request = SignableRequest::new("POST", url, headers.into_iter(), SignableBody::Bytes(body))
        .map_err(|error| format!("Bedrock への要求に署名できませんでした ({error})"))?;
    let (instructions, _) = sign(request, &params)
        .map_err(|error| format!("Bedrock への要求に署名できませんでした ({error})"))?
        .into_parts();
    let mut out: Vec<(String, String)> = headers.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    out.extend(instructions.headers().map(|(k, v)| (k.to_owned(), v.to_owned())));
    Ok(out)
}

/// 署名済みの要求を送るクライアント。リダイレクトは追わない（転送先に一時トークンや本文を送らないため）。
fn client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| "Bedrock に接続する準備ができませんでした（TLS の初期化に失敗）。".to_owned())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Bedrock のエラー応答。
#[derive(Debug)]
struct ApiError {
    status: u16,
    /// `x-amzn-ErrorType` の先頭（例: `ValidationException`）。
    kind: String,
    message: String,
}

impl ApiError {
    fn retryable(&self) -> bool {
        matches!(self.status, 429 | 500 | 502 | 503 | 504)
            || ["Throttling", "ServiceUnavailable", "ModelNotReady", "InternalServer"].iter().any(|k| self.kind.contains(k))
    }

    /// 認証情報が古い・無効（取り直せば通る可能性がある）。
    fn stale_credentials(&self) -> bool {
        ["ExpiredToken", "UnrecognizedClient", "InvalidSignature"].iter().any(|k| self.kind.contains(k))
            || self.message.to_ascii_lowercase().contains("security token")
    }
}

/// エラー応答を、利用者向けの文にする。
fn describe_error(error: &ApiError, settings: &ConnectionSettings, model_id: &str) -> String {
    let profile = &settings.bedrock.profile;
    // 応答の本文（message）は判断にだけ使い、画面・ログには出さない（HTTP の状態と種類だけ出す）。
    let lower = error.message.to_ascii_lowercase();
    let message = if error.kind.is_empty() { format!("HTTP {}", error.status) } else { format!("HTTP {} {}", error.status, error.kind) };
    if error.stale_credentials() {
        format!("AWS の認証が切れています。ターミナルで `aws sso login --profile {profile}` を実行してください。")
    } else if error.kind.contains("AccessDenied") || error.status == 403 {
        format!("Bedrock からアクセスを拒否されました。モデル ID・リージョンの利用許可と、IAM の bedrock:InvokeModel 権限を確認してください。（{message}）")
    } else if lower.contains("on-demand throughput") || lower.contains("inference profile") {
        format!("モデル「{model_id}」はこのままの ID では呼び出せません。推論プロファイル ID（例: `global.` や `jp.` で始まる ID）か、その ARN を登録してください。")
    } else if error.kind.contains("ResourceNotFound") || error.status == 404 {
        format!("モデル「{model_id}」が見つかりません。リージョンとモデル ID、モデルの利用申請を確認してください。（{message}）")
    } else if (lower.contains("effort") || lower.contains("output_config")) && settings.effort.is_some() {
        format!(
            "このモデルは推論強度「{}」に対応していません。推論強度を「既定」にするか、別の値を選んでください。（{message}）",
            settings.effort.as_deref().unwrap_or_default()
        )
    } else if error.status == 429 || error.kind.contains("Throttling") {
        "Bedrock の利用上限に達しました（混雑またはクォータ）。しばらく待ってからやり直すか、同時に処理するファイル数を減らしてください。".into()
    } else {
        format!("Bedrock の呼び出しに失敗しました（{message}）。")
    }
}

enum CallError {
    Api(ApiError),
    /// 接続を確立できなかった（要求は届いていないので、再試行しても二重にならない）。
    Connect(String),
    Other(String),
}

/// InvokeModel を 1 回呼ぶ。
async fn invoke_once(credentials: &AwsCredentials, region: &str, model_id: &str, body: &[u8]) -> Result<Value, CallError> {
    let url = invoke_url(region, model_id);
    let headers = sign(credentials, region, &url, body).map_err(CallError::Other)?;
    let mut request = client().map_err(CallError::Other)?.post(&url).body(body.to_vec());
    for (name, value) in &headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let response = request.send().await.map_err(|error| {
        let message = "Bedrock に接続できませんでした。ネットワーク・プロキシとリージョンを確認してください。";
        // 接続を確立できなかった（要求はまだ届いていない）ときだけ、再試行してよい。
        if error.is_connect() {
            CallError::Connect(message.into())
        } else if error.is_timeout() {
            CallError::Other("Bedrock の応答がありませんでした（タイムアウト）。".into())
        } else {
            CallError::Other(message.into())
        }
    })?;
    if response.status().is_redirection() {
        return Err(CallError::Other("Bedrock から想定外の転送（リダイレクト）が返されました。プロキシやリージョンの設定を確認してください。".into()));
    }
    let status = response.status().as_u16();
    let kind = response
        .headers()
        .get("x-amzn-errortype")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(':').next().unwrap_or(v).to_owned())
        .unwrap_or_default();
    let text = response
        .text()
        .await
        .map_err(|_| CallError::Other("Bedrock の応答を受け取れませんでした（通信が途中で切れました）。".into()))?;
    if !(200..300).contains(&status) {
        // message は判断にだけ使う（describe_error は画面・ログに出さない）。JSON でない本文は使わない。
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let message = parsed["message"].as_str().or_else(|| parsed["Message"].as_str()).unwrap_or_default().to_owned();
        return Err(CallError::Api(ApiError { status, kind, message }));
    }
    serde_json::from_str(&text).map_err(|_| CallError::Other("Bedrock の応答を読み取れませんでした。".into()))
}


/// 再試行（混雑時は待って最大 3 回、認証切れは 1 回取り直す）を含めて呼ぶ。
async fn invoke(settings: &ConnectionSettings, model_id: &str, body: &Value) -> Result<Value, String> {
    let bedrock = &settings.bedrock;
    let body = serde_json::to_vec(body).map_err(|error| error.to_string())?;
    let mut credentials = credentials(&bedrock.profile, false).await?;
    let mut refreshed = false;
    let mut waits = [2u64, 4, 8].into_iter();
    loop {
        match invoke_once(&credentials, bedrock.region.trim(), model_id, &body).await {
            Ok(value) => return Ok(value),
            Err(CallError::Other(message)) => return Err(message),
            Err(CallError::Connect(message)) => match waits.next() {
                Some(seconds) => tokio::time::sleep(Duration::from_secs(seconds)).await,
                None => return Err(message),
            },
            Err(CallError::Api(error)) if error.stale_credentials() && !refreshed => {
                refreshed = true;
                credentials = super::bedrock::credentials(&bedrock.profile, true).await?;
            }
            Err(CallError::Api(error)) if error.retryable() => match waits.next() {
                Some(seconds) => tokio::time::sleep(Duration::from_secs(seconds)).await,
                None => return Err(describe_error(&error, settings, model_id)),
            },
            Err(CallError::Api(error)) => return Err(describe_error(&error, settings, model_id)),
        }
    }
}

/// LLM に渡すツールの定義（Messages API の形）。
fn tool_definitions(input: &ProposalInput) -> Vec<Value> {
    let mut tools = vec![json!({
        "name": TOOL_NAME,
        "description": tools::PROPOSE_DESCRIPTION,
        "input_schema": tools::propose_schema(),
    })];
    if let Some(source) = &input.visual {
        for (name, description, schema) in tools::view_tool_specs(source.is_pdf()) {
            tools.push(json!({"name": name, "description": description, "input_schema": schema}));
        }
    }
    tools
}

fn request_body(settings: &ConnectionSettings, tools: &[Value], messages: &[Value]) -> Value {
    let mut body = json!({
        "anthropic_version": ANTHROPIC_VERSION,
        "max_tokens": MAX_TOKENS,
        "tools": tools,
        "tool_choice": {"type": "auto"},
        "messages": messages,
    });
    if let Some(effort) = settings.effort.as_deref().filter(|e| !e.is_empty()) {
        body["output_config"] = json!({"effort": effort});
    }
    body
}

fn first_message(input: &ProposalInput) -> Value {
    let mut content: Vec<Value> = input
        .images
        .iter()
        .map(|png| json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": STANDARD.encode(png)}}))
        .collect();
    content.push(json!({"type": "text", "text": input.prompt}));
    json!({"role": "user", "content": content})
}

/// ツール呼び出しの往復の上限（画像を見るツールの回数の上限 ＋ 命名案の登録・言い直し）。
const MAX_TURNS: usize = crate::extract::MAX_VIEW_CALLS as usize + 4;

/// 1 ファイル分の命名案を得る。中止・制限時間は呼び出し側（Agent::propose）で扱う。
/// トークン使用量は `shared` に足していく（中止で途中で捨てられても、それまでの分が残る）。
pub(crate) async fn propose(
    settings: &ConnectionSettings,
    input: &ProposalInput,
    shared: Arc<Mutex<TokenUsage>>,
) -> Result<RawProposal, String> {
    let model_id = bedrock_model(settings).ok_or("Bedrock のモデル ID を 1 つ以上登録してください。")?;
    let model = model_id.as_str();
    converse(settings, input, model, shared, move |body| async move { invoke(settings, model, &body).await }).await
}

/// 1 ファイル分のトークン使用量の数え役。手放すとき（成功・失敗・中止のどれでも）に `llmfr.log` へ 1 行残す。
/// 残すのは数・モデル ID・概算の金額だけで、本文・名前は書かない。
struct Usage {
    label: String,
    shared: Arc<Mutex<TokenUsage>>,
    rate: Option<pricing::Rate>,
    outcome: &'static str,
}

impl Usage {
    fn new(label: &str, model: &str, rate: Option<pricing::Rate>, shared: Arc<Mutex<TokenUsage>>) -> Self {
        if let Ok(mut usage) = shared.lock() {
            usage.model = model.to_owned();
        }
        Self { label: label.to_owned(), shared, rate, outcome: "中断" }
    }

    /// 応答の `usage` を足す。
    fn add(&mut self, reported: &Value) {
        let n = |key: &str| reported[key].as_u64().unwrap_or(0);
        if let Ok(mut usage) = self.shared.lock() {
            usage.calls += 1;
            usage.input_tokens += n("input_tokens");
            usage.output_tokens += n("output_tokens");
            usage.cache_write_tokens += n("cache_creation_input_tokens");
            usage.cache_read_tokens += n("cache_read_input_tokens");
            usage.usd = self.rate.as_ref().map(|rate| pricing::cost_usd(&usage, rate));
        }
    }

    fn summary(&self) -> Option<String> {
        let usage = self.shared.lock().ok()?.clone();
        if usage.calls == 0 {
            return None;
        }
        Some(pricing::summary("Bedrock 使用量", &self.label, self.outcome, &usage))
    }
}

impl Drop for Usage {
    fn drop(&mut self) {
        if let Some(line) = self.summary() {
            crate::log_line(&line);
        }
    }
}

/// ツールの往復。`call` は要求の本文を受け取り、応答の本文を返す（テストでは台本の応答を返す）。
async fn converse<F, Fut>(
    settings: &ConnectionSettings,
    input: &ProposalInput,
    model_id: &str,
    shared: Arc<Mutex<TokenUsage>>,
    call: F,
) -> Result<RawProposal, String>
where
    F: FnMut(Value) -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    // 中止・制限時間でこの処理ごと捨てられたときは、「中断」のまま記録される。
    let rate = pricing::rate_for(&settings.pricing, Provider::ClaudeBedrock, model_id);
    let mut usage = Usage::new(&input.label, model_id, rate, shared);
    let result = converse_counted(settings, input, model_id, call, &mut usage).await;
    usage.outcome = if result.is_ok() { "成功" } else { "失敗" };
    result
}

async fn converse_counted<F, Fut>(
    settings: &ConnectionSettings,
    input: &ProposalInput,
    model_id: &str,
    mut call: F,
    usage: &mut Usage,
) -> Result<RawProposal, String>
where
    F: FnMut(Value) -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    let tools = tool_definitions(input);
    let mut messages = vec![first_message(input)];
    let mut rejected: Vec<String> = Vec::new();
    let mut nudged = false;
    let mut said = String::new();
    for _ in 0..MAX_TURNS {
        let response = call(request_body(settings, &tools, &messages)).await?;
        usage.add(&response["usage"]);
        let content = response["content"].as_array().cloned().unwrap_or_default();
        let text: String = content
            .iter()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("");
        if !text.trim().is_empty() {
            said = text.trim().to_owned();
        }
        let calls: Vec<&Value> = content.iter().filter(|block| block["type"] == "tool_use").collect();
        if calls.is_empty() {
            match response["stop_reason"].as_str().unwrap_or("") {
                "end_turn" | "stop_sequence" | "" if !nudged => {
                    // 1 度だけ、ツールで登録するよう促す。
                    nudged = true;
                    if !content.is_empty() {
                        messages.push(json!({"role": "assistant", "content": content}));
                    }
                    messages.push(json!({"role": "user", "content": [{"type": "text", "text": "命名案は、ツール propose_filename を呼んで登録してください。"}]}));
                    continue;
                }
                "end_turn" | "stop_sequence" | "" => return Err(not_registered(&rejected, &said)),
                "max_tokens" => return Err("LLM の応答が長すぎて途中で終わりました。推論強度を下げてやり直してください。".into()),
                "refusal" => return Err("LLM がこのファイルへの応答を断りました（refusal）。".into()),
                reason => return Err(format!("LLM の応答が完了しませんでした（{reason}）。{}", not_registered(&rejected, &said))),
            }
        }
        let mut results = Vec::new();
        for call in calls {
            let id = call["id"].as_str().unwrap_or_default().to_owned();
            let name = call["name"].as_str().unwrap_or_default();
            let arguments: Map<String, Value> = call["input"].as_object().cloned().unwrap_or_default();
            if name == TOOL_NAME {
                match tools::validate(&arguments) {
                    Ok(proposed) => {
                        return Ok(RawProposal {
                            name: proposed.name,
                            reason: proposed.reason,
                            confidence: proposed.confidence,
                            model: Some(model_id.to_owned()),
                            effort: settings.effort.clone(),
                        })
                    }
                    Err(error) => results.push(tool_error(&id, &error)),
                }
            } else if name == PAGE_TOOL || name == REGION_TOOL {
                match tools::view_image(input.visual.clone(), name, arguments).await {
                    Ok(view) => results.push(json!({
                        "type": "tool_result",
                        "tool_use_id": id,
                        "content": [
                            {"type": "text", "text": view.description},
                            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": STANDARD.encode(&view.png)}}
                        ]
                    })),
                    Err(error) => results.push(tool_error(&id, &error)),
                }
            } else {
                // 渡していないツールは実行しない。
                let shown: String = name.chars().take(60).collect();
                if !rejected.contains(&shown) {
                    rejected.push(shown);
                }
                results.push(tool_error(&id, "Unknown tool."));
            }
        }
        // 考えた内容（thinking）も含め、応答はそのまま返す。
        messages.push(json!({"role": "assistant", "content": content}));
        messages.push(json!({"role": "user", "content": results}));
    }
    Err(format!("ツールの呼び出しが多すぎるため中止しました。{}", not_registered(&rejected, &said)))
}

fn tool_error(id: &str, message: &str) -> Value {
    json!({"type": "tool_result", "tool_use_id": id, "is_error": true, "content": [{"type": "text", "text": message}]})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Provider;

    fn settings() -> ConnectionSettings {
        let mut s = ConnectionSettings { provider: Provider::ClaudeBedrock, ..Default::default() };
        s.bedrock.profile = "dev".into();
        s.bedrock.region = "ap-northeast-1".into();
        s.bedrock.model_ids = vec!["global.anthropic.claude-sonnet-5-5".into()];
        s
    }

    #[test]
    fn reads_exported_credentials_without_exposing_them() {
        let now = SystemTime::now();
        let expires = chrono::DateTime::<chrono::Utc>::from(now + Duration::from_secs(3600)).to_rfc3339();
        let stdout = format!(
            r#"{{"Version":1,"AccessKeyId":"AKIDEXAMPLE","SecretAccessKey":"secret-example","SessionToken":"token-example","Expiration":"{expires}"}}"#
        );
        let credentials = parse_credentials(&stdout, now).unwrap();
        assert_eq!(credentials.access_key_id, "AKIDEXAMPLE");
        assert_eq!(credentials.session_token.as_deref(), Some("token-example"));
        // 期限の 5 分前に取り直す。
        let left = credentials.renew_at.saturating_duration_since(Instant::now());
        assert!(left > Duration::from_secs(50 * 60) && left <= Duration::from_secs(55 * 60), "{left:?}");
        assert!(!format!("{credentials:?}").contains("secret"));
        // 期限なし・空のキーは扱いを分ける。
        let no_expiry = parse_credentials(r#"{"AccessKeyId":"A","SecretAccessKey":"S"}"#, now).unwrap();
        assert!(no_expiry.session_token.is_none());
        assert!(parse_credentials(r#"{"AccessKeyId":"","SecretAccessKey":"S"}"#, now).is_none());
        assert!(parse_credentials("not json", now).is_none());
    }

    #[test]
    fn credential_errors_point_to_the_fix() {
        assert!(credentials_error("dev", "Error loading SSO Token: Token for x does not exist").contains("aws sso login --profile dev"));
        assert!(credentials_error("dev", "The config profile (dev) could not be found").contains("見つかりません"));
        assert!(credentials_error("dev", "'aws' is not recognized as an internal or external command").contains("インストール"));
        assert!(credentials_error("dev", "aws: error: argument operation: Invalid choice").contains("v2"));
        // 分類できない出力は、画面・ログに出さない。
        assert!(!credentials_error("dev", "secret-ish output XYZ").contains("XYZ"));
        // プロファイル名は aws.exe の 1 つの引数になる。シェルの記号・空白・先頭の - は受け付けない。
        assert!(valid_profile("dev-sso_1") && valid_profile("team/admin@x"));
        for bad in ["", "a&calc", "a|b", "a b", "-x", "a\"b", "a%PATH%"] {
            assert!(!valid_profile(bad), "{bad}");
        }
    }

    #[test]
    fn builds_invoke_url_and_checks_region() {
        assert_eq!(
            invoke_url("us-east-1", "global.anthropic.claude-opus-5-5"),
            "https://bedrock-runtime.us-east-1.amazonaws.com/model/global.anthropic.claude-opus-5-5/invoke"
        );
        assert_eq!(
            invoke_url("us-east-1", "arn:aws:bedrock:us-east-1:123456789012:inference-profile/x"),
            "https://bedrock-runtime.us-east-1.amazonaws.com/model/arn%3Aaws%3Abedrock%3Aus-east-1%3A123456789012%3Ainference-profile%2Fx/invoke"
        );
        assert!(valid_region("ap-northeast-1"));
        assert!(!valid_region("evil.example.com/"));
        assert!(!valid_region(""));
    }

    #[test]
    fn signs_with_sigv4_headers() {
        let credentials = AwsCredentials {
            access_key_id: "AKIDEXAMPLE".into(),
            secret_access_key: "secret-example".into(),
            session_token: Some("token-example".into()),
            renew_at: Instant::now(),
        };
        let url = invoke_url("us-east-1", "m");
        let headers = sign(&credentials, "us-east-1", &url, b"{}").unwrap();
        let get = |name: &str| headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        let authorization = get("authorization").unwrap();
        assert!(authorization.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"));
        assert!(authorization.contains("/us-east-1/bedrock/aws4_request"));
        assert!(authorization.contains("SignedHeaders=accept;content-type;host;"), "{authorization}");
        assert!(get("x-amz-date").is_some());
        assert_eq!(get("x-amz-security-token").as_deref(), Some("token-example"));
        assert_eq!(get("content-type").as_deref(), Some("application/json"));
    }

    #[test]
    fn request_body_sets_effort_only_when_chosen() {
        let mut s = settings();
        let body = request_body(&s, &[], &[]);
        assert_eq!(body["anthropic_version"], ANTHROPIC_VERSION);
        assert!(body.get("output_config").is_none());
        assert!(body.get("thinking").is_none());
        s.effort = Some("high".into());
        assert_eq!(request_body(&s, &[], &[])["output_config"]["effort"], "high");
    }

    #[test]
    fn offers_only_own_tools() {
        let input = ProposalInput { prompt: "p".into(), images: vec![vec![1, 2]], visual: None, label: String::new() };
        let names: Vec<String> = tool_definitions(&input).iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect();
        assert_eq!(names, [TOOL_NAME]);
        let first = first_message(&input);
        assert_eq!(first["content"][0]["type"], "image");
        assert_eq!(first["content"][1]["text"], "p");
    }

    /// 台本の応答を順に返し、送られた要求の本文を記録する。
    async fn run_script(settings: &ConnectionSettings, script: Vec<Value>) -> (Result<RawProposal, String>, Vec<Value>) {
        let input = ProposalInput { prompt: "p".into(), images: Vec::new(), visual: None, label: String::new() };
        let sent = std::sync::Mutex::new(Vec::new());
        let mut replies = script.into_iter();
        let result = converse(settings, &input, "m", Arc::default(), |body| {
            sent.lock().unwrap().push(body);
            let reply = replies.next().ok_or_else(|| "台本の終わり".to_owned());
            async move { reply }
        })
        .await;
        (result, sent.into_inner().unwrap())
    }

    fn tool_use(id: &str, name: &str, input: Value) -> Value {
        json!({"type": "tool_use", "id": id, "name": name, "input": input})
    }

    #[tokio::test]
    async fn tool_loop_rejects_other_tools_and_keeps_thinking() {
        let mut s = settings();
        s.effort = Some("low".into());
        let thinking = json!({"type": "thinking", "thinking": "考え中", "signature": "sig"});
        let script = vec![
            // 渡していないツールと、画像の無いファイルでの view_page はエラーで返す。
            json!({"stop_reason": "tool_use", "content": [
                thinking.clone(),
                tool_use("t1", "bash", json!({"command": "dir"})),
                tool_use("t2", PAGE_TOOL, json!({"page": 1})),
            ]}),
            // 引数が足りない命名案はエラーで返し、言い直しを受け付ける。
            json!({"stop_reason": "tool_use", "content": [tool_use("t3", TOOL_NAME, json!({"name": "a"}))]}),
            json!({"stop_reason": "tool_use", "content": [tool_use("t4", TOOL_NAME, json!({"name": " 見積書 ", "reason": "表題", "confidence": 0.9}))]}),
        ];
        let (result, sent) = run_script(&s, script).await;
        let proposal = result.unwrap();
        assert_eq!(proposal.name, "見積書");
        assert_eq!(proposal.effort.as_deref(), Some("low"));
        assert_eq!(sent.len(), 3);
        let second = &sent[1]["messages"];
        // 考えた内容は手を加えずに返す。
        assert_eq!(second[1]["role"], "assistant");
        assert_eq!(second[1]["content"][0], thinking);
        let results = second[2]["content"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(|r| r["is_error"] == true));
        assert_eq!(results[0]["tool_use_id"], "t1");
        assert_eq!(sent[2]["messages"][4]["content"][0]["is_error"], true);
        assert_eq!(sent[0]["output_config"]["effort"], "low");
    }

    #[test]
    fn usage_is_summed_per_file() {
        let shared: Arc<Mutex<TokenUsage>> = Arc::default();
        let rate = pricing::Rate { input: 4.0, output: 20.0, cache_read: 0.4 };
        let mut usage = Usage::new("f1", "global.anthropic.claude-opus-5-5", Some(rate), shared.clone());
        usage.add(&json!({"input_tokens": 1200, "output_tokens": 80, "cache_read_input_tokens": 5}));
        usage.add(&json!({"input_tokens": 3800, "output_tokens": 20, "cache_creation_input_tokens": 7}));
        usage.add(&Value::Null);
        usage.outcome = "成功";
        let line = usage.summary().unwrap();
        assert!(line.starts_with(
            "Bedrock 使用量 f1: 結果=成功 モデル=global.anthropic.claude-opus-5-5 呼び出し=3 入力=5000 出力=100 キャッシュ作成=7 キャッシュ読込=5 概算=$0.02"
        ), "{line}");
        let total = shared.lock().unwrap().clone();
        assert_eq!((total.calls, total.input_tokens, total.output_tokens), (3, 5000, 100));
        // 5000 × $4 + 100 × $20（100 万トークンあたり）＋ キャッシュの概算
        assert!((total.usd.unwrap() - 0.022).abs() < 0.0001, "{:?}", total.usd);
        let unknown = Usage::new("f2", "x", None, Arc::default());
        assert!(unknown.summary().is_none());
    }

    #[tokio::test]
    async fn tool_loop_nudges_once_then_reports() {
        let s = settings();
        let said = json!({"stop_reason": "end_turn", "content": [{"type": "text", "text": "名前は見積書です"}]});
        let (result, sent) = run_script(&s, vec![said.clone(), said]).await;
        let error = result.unwrap_err();
        assert!(error.contains("命名案が登録されませんでした"), "{error}");
        assert!(error.contains("名前は見積書です"), "{error}");
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1]["messages"][2]["role"], "user");

        let cut = json!({"stop_reason": "max_tokens", "content": []});
        let (result, _) = run_script(&s, vec![cut]).await;
        assert!(result.unwrap_err().contains("推論強度を下げて"));
    }

    #[tokio::test]
    async fn bedrock_agent_does_not_start_an_adapter() {
        let launch = super::super::Launch { check_login: false, ..Default::default() };
        let _agent = super::super::Agent::start_with(&settings(), launch).await.unwrap();
        #[cfg(feature = "subscription")]
        assert!(_agent.connection.is_none());
    }

    /// Business 版: Bedrock 以外の接続先は、設定が書き換えられていても起動・確認・一覧の取得をしない。
    #[cfg(not(feature = "subscription"))]
    #[tokio::test]
    async fn business_refuses_subscription_providers() {
        for provider in [Provider::ClaudeSubscription, Provider::ChatGptSubscription] {
            let settings = ConnectionSettings { provider, ..ConnectionSettings::default() };
            let launch = super::super::Launch { check_login: false, ..Default::default() };
            let error = super::super::Agent::start_with(&settings, launch.clone()).await.err().unwrap();
            assert_eq!(error, super::super::BEDROCK_ONLY);
            assert!(!super::super::check_connection(&settings).await.ok);
            assert_eq!(super::super::load_models_with(&settings, &launch).await.unwrap_err(), super::super::BEDROCK_ONLY);
        }
    }

    #[test]
    fn describes_bedrock_errors() {
        let s = settings();
        let e = |status, kind: &str, message: &str| ApiError { status, kind: kind.into(), message: message.into() };
        let text = |error: ApiError| describe_error(&error, &s, "m");
        assert!(text(e(403, "ExpiredTokenException", "The security token included in the request is expired")).contains("aws sso login --profile dev"));
        assert!(text(e(403, "AccessDeniedException", "not authorized")).contains("bedrock:InvokeModel"));
        assert!(text(e(400, "ValidationException", "Invocation of model ID m with on-demand throughput isn't supported.")).contains("推論プロファイル"));
        assert!(text(e(404, "ResourceNotFoundException", "Model not found")).contains("見つかりません"));
        assert!(text(e(429, "ThrottlingException", "Too many requests")).contains("利用上限"));
        let mut with_effort = settings();
        with_effort.effort = Some("max".into());
        let error = e(400, "ValidationException", "output_config.effort: unsupported value");
        assert!(describe_error(&error, &with_effort, "m").contains("推論強度「max」"));
        // 応答の本文は出さず、HTTP の状態と種類だけ出す。
        let other = text(e(400, "ValidationException", "body with PRIVATE text"));
        assert!(other.contains("HTTP 400 ValidationException") && !other.contains("PRIVATE"), "{other}");
        assert!(!text(e(403, "AccessDeniedException", "PRIVATE")).contains("PRIVATE"));
        assert!(e(503, "ServiceUnavailableException", "").retryable());
        assert!(!e(400, "ValidationException", "").retryable());
    }
}
