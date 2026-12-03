//! LLM 接続（担当 B）: ACP クライアントと MCP サーバー。
//!
//! 経路: 本アプリ → ACP（stdio JSON-RPC）→ アダプター（Claude / Codex）→ LLM
//!       → MCP（ループバック HTTP、Bearer トークン）→ 本アプリ。
//! Amazon Bedrock だけは、本アプリから InvokeModel を直接呼び、ツールの往復も本アプリで行う（`bedrock.rs`）。
//!
//! 版ごとに、使う接続のコードだけをビルドに含める（Cargo の feature。どちらか片方だけ）。
//! - `subscription`（通常版）: サブスク接続（ACP・MCP サーバー・Codex の専用フォルダ）だけ。Bedrock のコードは入らない。
//! - `bedrock`（Business 版）: Amazon Bedrock 直結だけ。サブスク接続のコードは入らない。
#![allow(dead_code)]

#[cfg(all(feature = "subscription", feature = "bedrock"))]
compile_error!("feature `subscription`（通常版）と `bedrock`（Business 版）は、どちらか片方だけを有効にしてください。");
#[cfg(not(any(feature = "subscription", feature = "bedrock")))]
compile_error!("feature `subscription`（通常版）か `bedrock`（Business 版）のどちらかを有効にしてください。");

#[cfg(feature = "subscription")]
mod acp;
#[cfg(feature = "bedrock")]
mod bedrock;
#[cfg(feature = "subscription")]
mod codexhome;
mod login;
#[cfg(feature = "subscription")]
mod mcp;
mod models;
mod pricing;
mod tools;

use std::{path::PathBuf, time::Duration};

use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::model::{ConnectionCheck, ConnectionSettings, ModelCatalog, ModelPrice, Provider, TokenUsage};

pub use tools::{PAGE_TOOL, REGION_TOOL};
#[cfg(feature = "subscription")]
use acp::{Adapter, Applied, Connection};
#[cfg(feature = "subscription")]
use mcp::ProposalEndpoint;

pub(crate) const CANCELLED: &str = "命名案の作成を中止しました。";

/// この exe が Business 版（Amazon Bedrock 専用）か。
pub const BUSINESS: bool = cfg!(feature = "bedrock");

/// Business 版で、Bedrock 以外の接続先が渡されたときのエラー。
pub(crate) const BEDROCK_ONLY: &str = "この版（LLMFileRename Business）は Amazon Bedrock 専用です。サブスク接続には対応していません。";

/// 通常版で、Amazon Bedrock が渡されたときのエラー。
pub(crate) const SUBSCRIPTION_ONLY: &str = "この版（LLMFileRename）はサブスク接続専用です。Amazon Bedrock は LLMFileRename Business で使えます。";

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

#[derive(Clone, Debug)]
pub struct ProposalInput {
    pub prompt: String,
    pub images: Vec<Vec<u8>>,
    /// 画像を見るツールの元（画像ファイル・PDF）。あれば LLM が MCP の `view_page`・`view_region` で
    /// ページや一部を画像で見られる。同じファイルの聞き直しでは同じものを渡す（回数をファイル単位で数える）。
    pub visual: Option<std::sync::Arc<crate::extract::VisualSource>>,
    /// ログに残すときの識別子（一覧の行の ID）。ファイル名・中身は入れない。
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct RawProposal {
    pub name: String,
    pub reason: String,
    pub confidence: f32,
    /// アダプターが報告した実際のモデル（取れなければ選択値）。
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// ログイン状態を確認する（サブスクで使えるか）。
pub async fn check_connection(settings: &ConnectionSettings) -> ConnectionCheck {
    login::check(settings).await
}

/// アダプターから、モデルと推論強度の選択肢を取得する。
pub async fn load_models(settings: &ConnectionSettings) -> Result<ModelCatalog, String> {
    load_models_with(settings, &Launch::default()).await
}

pub(crate) async fn load_models_with(settings: &ConnectionSettings, launch: &Launch) -> Result<ModelCatalog, String> {
    if settings.provider == Provider::ClaudeBedrock {
        return bedrock_catalog(settings);
    }
    subscription_catalog(settings, launch).await
}

/// Bedrock は設定のモデル ID 一覧を使う（アダプターは起動しない）。
#[cfg(feature = "bedrock")]
fn bedrock_catalog(settings: &ConnectionSettings) -> Result<ModelCatalog, String> {
    login::validate_bedrock(settings)?;
    Ok(models::bedrock_catalog(settings))
}

#[cfg(not(feature = "bedrock"))]
fn bedrock_catalog(_settings: &ConnectionSettings) -> Result<ModelCatalog, String> {
    Err(SUBSCRIPTION_ONLY.into())
}

#[cfg(not(feature = "subscription"))]
async fn subscription_catalog(_settings: &ConnectionSettings, _launch: &Launch) -> Result<ModelCatalog, String> {
    Err(BEDROCK_ONLY.into())
}

#[cfg(feature = "subscription")]
async fn subscription_catalog(settings: &ConnectionSettings, launch: &Launch) -> Result<ModelCatalog, String> {
    ensure_login(settings, launch).await?;
    let work = async {
        let mut connection = Connection::spawn(settings, launch).await?;
        let created = connection.new_session(None).await;
        let catalog = created.map(|result| match connection.adapter() {
            Adapter::Claude => models::claude_catalog(&result),
            Adapter::Codex => models::codex_catalog(&result),
        });
        connection.shutdown().await;
        catalog
    };
    let catalog = timeout(Duration::from_secs(90), work)
        .await
        .map_err(|_| "モデル一覧の取得がタイムアウトしました。".to_owned())??;
    if catalog.models.is_empty() {
        return Err("アダプターからモデル一覧を取得できませんでした。".into());
    }
    Ok(catalog)
}

/// 保存済みのモデル一覧を返す前に整える（前の版で保存した Bedrock の一覧には推論強度の選択肢が無い）。
#[cfg_attr(not(feature = "bedrock"), allow(unused_variables))]
pub fn refresh_cached_catalog(provider: Provider, catalog: &mut ModelCatalog) {
    #[cfg(feature = "bedrock")]
    if provider == Provider::ClaudeBedrock {
        for model in &mut catalog.models {
            model.efforts = models::bedrock_efforts();
        }
    }
}

/// モデル ID ごとの単価の初期値（設定画面の欄に薄く出す）。分からないモデルは None。
pub fn default_prices(model_ids: &[String]) -> Vec<Option<ModelPrice>> {
    model_ids.iter().map(|id| pricing::default_price(id)).collect()
}

/// 単価表に Claude サブスクの行として並べるモデル（初期値のあるもの）。
pub fn claude_price_models() -> Vec<String> {
    pricing::claude_models()
}

/// 起動前の関門: サブスク（または設定済みの Bedrock）でなければ起動しない。
async fn ensure_login(settings: &ConnectionSettings, launch: &Launch) -> Result<(), String> {
    if !launch.check_login {
        return Ok(());
    }
    let check = login::check(settings).await;
    if check.ok {
        Ok(())
    } else {
        Err(check.message)
    }
}

/// 1 度に 1 ファイルを処理する LLM セッション。並列にするときは Agent を複数起動する。
pub struct Agent {
    settings: ConnectionSettings,
    launch: Launch,
    #[cfg(feature = "subscription")]
    connection: Option<Connection>,
    /// 直前の `propose` のトークン使用量（Bedrock は実際の概算、サブスクは API 換算）。
    last_usage: Option<TokenUsage>,
}

impl Agent {
    /// ログイン状態を確認し（サブスクでなければ起動しない）、アダプターを起動して初期化する。
    pub async fn start(settings: &ConnectionSettings) -> Result<Agent, String> {
        Self::start_with(settings, Launch::default()).await
    }

    pub(crate) async fn start_with(settings: &ConnectionSettings, launch: Launch) -> Result<Agent, String> {
        if settings.provider == Provider::ClaudeBedrock {
            return Self::start_bedrock(settings, launch).await;
        }
        Self::start_subscription(settings, launch).await
    }

    /// Bedrock は Rust から直接呼ぶ（アダプターは起動しない）。
    #[cfg(feature = "bedrock")]
    async fn start_bedrock(settings: &ConnectionSettings, launch: Launch) -> Result<Agent, String> {
        login::validate_bedrock(settings)?;
        ensure_login(settings, &launch).await?;
        Ok(Agent { settings: settings.clone(), launch, last_usage: None })
    }

    #[cfg(not(feature = "bedrock"))]
    async fn start_bedrock(_settings: &ConnectionSettings, _launch: Launch) -> Result<Agent, String> {
        Err(SUBSCRIPTION_ONLY.into())
    }

    #[cfg(not(feature = "subscription"))]
    async fn start_subscription(_settings: &ConnectionSettings, _launch: Launch) -> Result<Agent, String> {
        Err(BEDROCK_ONLY.into())
    }

    #[cfg(feature = "subscription")]
    async fn start_subscription(settings: &ConnectionSettings, launch: Launch) -> Result<Agent, String> {
        ensure_login(settings, &launch).await?;
        let connection = Connection::spawn(settings, &launch).await?;
        Ok(Agent { settings: settings.clone(), launch, connection: Some(connection), last_usage: None })
    }

    /// 1 ファイル分。新しいセッションを開き、専用の MCP サーバーを渡して、
    /// `propose_filename` が呼ばれるのを待つ（Bedrock は直接呼んでツールの往復を行う）。
    pub async fn propose(&mut self, input: ProposalInput, cancel: &CancellationToken) -> Result<RawProposal, String> {
        let limit = Duration::from_secs(self.settings.timeout_secs.max(1));
        self.last_usage = None;
        let outcome = if self.settings.provider == Provider::ClaudeBedrock {
            self.propose_bedrock(&input, cancel, limit).await?
        } else {
            self.propose_subscription(&input, cancel, limit).await?
        };
        match outcome {
            Outcome::Done(Ok(proposal)) => Ok(proposal),
            Outcome::Done(Err(error)) => {
                // 接続が死んでいたら捨てる（次の propose で起動し直す）。
                #[cfg(feature = "subscription")]
                if let Some(connection) = self.connection.as_mut() {
                    if !connection.is_alive() {
                        self.connection = None;
                    }
                }
                Err(error)
            }
            Outcome::Cancelled => {
                self.discard().await;
                Err(CANCELLED.into())
            }
            Outcome::TimedOut => {
                self.discard().await;
                Err(format!("制限時間（{}秒）内に命名案が得られませんでした。", limit.as_secs()))
            }
        }
    }

    #[cfg(feature = "bedrock")]
    async fn propose_bedrock(&mut self, input: &ProposalInput, cancel: &CancellationToken, limit: Duration) -> Result<Outcome, String> {
        let settings = self.settings.clone();
        let shared = std::sync::Arc::new(std::sync::Mutex::new(TokenUsage::default()));
        let outcome = guard(cancel, limit, bedrock::propose(&settings, input, shared.clone())).await;
        // 失敗・中止・制限時間切れでも、それまでに使った分を残す。
        let usage = shared.lock().map(|u| u.clone()).unwrap_or_default();
        if usage.calls > 0 {
            self.last_usage = Some(usage);
        }
        Ok(outcome)
    }

    #[cfg(not(feature = "bedrock"))]
    async fn propose_bedrock(&mut self, _input: &ProposalInput, _cancel: &CancellationToken, _limit: Duration) -> Result<Outcome, String> {
        Err(SUBSCRIPTION_ONLY.into())
    }

    #[cfg(not(feature = "subscription"))]
    async fn propose_subscription(&mut self, _input: &ProposalInput, _cancel: &CancellationToken, _limit: Duration) -> Result<Outcome, String> {
        Err(BEDROCK_ONLY.into())
    }

    #[cfg(feature = "subscription")]
    async fn propose_subscription(&mut self, input: &ProposalInput, cancel: &CancellationToken, limit: Duration) -> Result<Outcome, String> {
        let endpoint = ProposalEndpoint::start(input.visual.clone()).await?;
        let outcome = guard(cancel, limit, self.run(&endpoint, input)).await;
        self.collect_usage(&input.label, &outcome);
        Ok(outcome)
    }

    /// サブスク接続: アダプターが報告した使用量に API 換算の金額を付け、ログに 1 行残す。
    /// 応答を受け取れなかったとき（中止・制限時間切れ・接続切れ）は、アダプターから数が届かないので残せない。
    #[cfg(feature = "subscription")]
    fn collect_usage(&mut self, label: &str, outcome: &Outcome) {
        let Some(connection) = self.connection.as_mut() else { return };
        let rows = std::mem::take(&mut connection.observed.usage);
        let observed = std::mem::take(&mut connection.observed.models);
        let fallback = observed.first().cloned().or_else(|| self.settings.model.clone()).unwrap_or_default();
        let mut models: Vec<String> = Vec::new();
        let mut total: Option<TokenUsage> = None;
        for mut row in rows {
            if row.model.is_empty() {
                row.model = fallback.clone();
            }
            row.usd = pricing::rate_for(&self.settings.pricing, self.settings.provider, &row.model)
                .map(|rate| pricing::cost_usd(&row, &rate));
            if !models.contains(&row.model) {
                models.push(row.model.clone());
            }
            // 金額は全部のモデルの単価が分かるときだけ足す（merge が None にする）。
            total = TokenUsage::merge(total, Some(row));
        }
        let Some(mut total) = total else { return };
        total.model = models.join("+");
        total.calls = 1;
        let result = match outcome {
            Outcome::Done(Ok(_)) => "成功",
            Outcome::Done(Err(_)) => "失敗",
            Outcome::Cancelled | Outcome::TimedOut => "中断",
        };
        crate::log_line(&pricing::summary("サブスク使用量", label, result, &total));
        self.last_usage = Some(total);
    }

    /// 直前の `propose` のトークン使用量を受け取る（報告が無ければ None）。
    pub fn take_usage(&mut self) -> Option<TokenUsage> {
        self.last_usage.take()
    }

    async fn discard(&mut self) {
        #[cfg(feature = "subscription")]
        if let Some(connection) = self.connection.take() {
            connection.shutdown().await;
        }
    }

    #[cfg(feature = "subscription")]
    async fn run(&mut self, endpoint: &ProposalEndpoint, input: &ProposalInput) -> Result<RawProposal, String> {
        if self.connection.is_none() {
            self.connection = Some(Connection::spawn(&self.settings, &self.launch).await?);
        }
        let settings = self.settings.clone();
        let connection = self.connection.as_mut().expect("connection");
        let created = connection.new_session(Some(endpoint)).await?;
        let applied = connection.apply_selection(&settings, &created).await?;
        let stop = connection.prompt(&input.prompt, &input.images).await;
        // 実際のモデル名は、使用量の集計（collect_usage）でも使うので取り出さずに写す（そちらで空にする）。
        let session_models = connection.observed.models.clone();
        let rejected = std::mem::take(&mut connection.observed.rejected);
        let said = connection.observed.last_text.trim().to_owned();
        if let Some(proposed) = endpoint.result() {
            return Ok(finish(proposed, &applied, &session_models));
        }
        let stop = stop?;
        match stop.as_str() {
            "cancelled" => Err(CANCELLED.into()),
            "end_turn" | "" => Err(not_registered(&rejected, &said)),
            reason => Err(format!("LLM の応答が完了しませんでした（{reason}）。{}", not_registered(&rejected, &said))),
        }
    }

    pub async fn shutdown(mut self) {
        self.discard().await;
    }
}

enum Outcome {
    Done(Result<RawProposal, String>),
    Cancelled,
    TimedOut,
}

/// 中止と制限時間を見ながら待つ。
async fn guard(
    cancel: &CancellationToken,
    limit: Duration,
    work: impl std::future::Future<Output = Result<RawProposal, String>>,
) -> Outcome {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Outcome::Cancelled,
        result = timeout(limit, work) => match result {
            Ok(result) => Outcome::Done(result),
            Err(_) => Outcome::TimedOut,
        },
    }
}

#[cfg(feature = "subscription")]
fn finish(proposed: tools::Proposed, applied: &Applied, observed_models: &[String]) -> RawProposal {
    RawProposal {
        name: proposed.name,
        reason: proposed.reason,
        confidence: proposed.confidence,
        model: observed_models.first().cloned().or_else(|| applied.model.clone()),
        effort: applied.effort.clone(),
    }
}

/// エラーの文に付ける、LLM の返答の前置き（ここから後はログに残さない）。
pub(crate) const REPLY_MARK: &str = " LLM の返答: ";

fn not_registered(rejected: &[String], said: &str) -> String {
    let mut message = String::from("命名案が登録されませんでした。");
    if !rejected.is_empty() {
        message.push_str(&format!(" 許可していない操作の要求を拒否しました（{}）。", rejected.join("、")));
    }
    let said: String = said.chars().take(120).collect();
    if !said.is_empty() {
        message.push_str(REPLY_MARK);
        message.push_str(&said);
    }
    message
}

// 模擬アダプターで ACP の往復を確かめるテスト（サブスク接続のコードがある通常版だけ）。
#[cfg(all(test, feature = "subscription"))]
mod tests;
