//! 模擬アダプター（tests/mock-acp.mjs）での往復テストと、`#[ignore]` の実機テスト。
//!
//! 実機テスト: `cargo test -- --ignored --nocapture live_` （サブスクで少量の呼び出しのみ。API 料金は発生しない）

use std::{path::PathBuf, sync::Once, time::{Duration, Instant}};

use tokio_util::sync::CancellationToken;

use super::*;
use crate::model::{BedrockSettings, ConnectionSettings, Provider};

fn mock() -> Launch {
    Launch {
        entry: Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock-acp.mjs")),
        check_login: false,
        codex_home: Some(std::env::temp_dir().join(format!("llmfrtest-codex-{}", uuid::Uuid::new_v4()))),
    }
}

/// API 料金につながる環境変数をわざと設定し、子プロセスに渡らないことを模擬アダプターに確認させる。
fn poison_env() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        for key in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "OPENAI_API_KEY",
            "CODEX_API_KEY",
            "OPENAI_BASE_URL",
        ] {
            std::env::set_var(key, "dummy-must-not-reach-adapter");
        }
    });
}

fn claude(model: Option<&str>, effort: Option<&str>) -> ConnectionSettings {
    ConnectionSettings {
        provider: Provider::ClaudeSubscription,
        model: model.map(str::to_owned),
        effort: effort.map(str::to_owned),
        timeout_secs: 20,
        ..Default::default()
    }
}

fn codex(model: Option<&str>, effort: Option<&str>) -> ConnectionSettings {
    ConnectionSettings { provider: Provider::ChatGptSubscription, ..claude(model, effort) }
}

fn input(marker: &str, images: usize) -> ProposalInput {
    ProposalInput { prompt: format!("MODE:{marker} 渡された内容だけを根拠に命名案を登録してください。"), images: vec![b"png".to_vec(); images], visual: None }
}

#[tokio::test]
async fn claude_round_trips_and_reuses_the_agent() {
    poison_env();
    let cancel = CancellationToken::new();
    let mut agent = Agent::start_with(&claude(Some("haiku"), Some("low")), mock()).await.unwrap();
    let first = agent.propose(input("ok", 2), &cancel).await.unwrap();
    assert_eq!(first.name, "20240101_見積書");
    assert!((first.confidence - 0.9).abs() < 1e-6);
    assert!(first.reason.contains("model=haiku;effort=low;mode=default;images=2"), "{}", first.reason);
    assert_eq!(first.model.as_deref(), Some("mock-haiku"));
    assert_eq!(first.effort.as_deref(), Some("low"));
    // 検証エラーを返されても再試行して登録できる。同じ Agent で次のファイルも処理できる。
    let retried = agent.propose(input("retry", 0), &cancel).await.unwrap();
    assert!(retried.reason.contains("images=0"));
    // 登録されないまま終わったらエラー。その後も使える。
    let none = agent.propose(input("none", 0), &cancel).await.unwrap_err();
    assert!(none.contains("命名案が登録されませんでした"), "{none}");
    assert!(agent.propose(input("ok", 0), &cancel).await.is_ok());
    agent.shutdown().await;
}

#[tokio::test]
async fn unsupported_effort_is_reported() {
    poison_env();
    let cancel = CancellationToken::new();
    let mut agent = Agent::start_with(&claude(Some("nofx"), Some("low")), mock()).await.unwrap();
    let error = agent.propose(input("ok", 0), &cancel).await.unwrap_err();
    assert!(error.starts_with("選択中の推論強度「low」"), "{error}");
    agent.shutdown().await;

    let mut agent = Agent::start_with(&claude(Some("haiku"), Some("high")), mock()).await.unwrap();
    let error = agent.propose(input("ok", 0), &cancel).await.unwrap_err();
    assert!(error.starts_with("選択中の推論強度「high」") && error.contains("low"), "{error}");
    agent.shutdown().await;
}

#[tokio::test]
async fn missing_model_or_effort_fails_before_prompting() {
    poison_env();
    let cancel = CancellationToken::new();
    let prefix = "選択中のモデル「gone」はこの接続先で使えなくなっています。接続設定で「モデル一覧を取得」してから選び直してください。";
    for settings in [claude(Some("gone"), None), codex(Some("gone"), Some("low"))] {
        let mut agent = Agent::start_with(&settings, mock()).await.unwrap();
        let error = agent.propose(input("ok", 0), &cancel).await.unwrap_err();
        assert!(error.starts_with(prefix), "{error}");
        agent.shutdown().await;
    }
    // Codex: モデルはあるが推論強度が無い。
    let mut agent = Agent::start_with(&codex(Some("gpt-m2"), Some("ultra")), mock()).await.unwrap();
    let error = agent.propose(input("ok", 0), &cancel).await.unwrap_err();
    assert!(error.starts_with("選択中の推論強度「ultra」") && error.contains("low"), "{error}");
    agent.shutdown().await;
}

#[tokio::test]
async fn codex_applies_model_effort_and_read_only_mode() {
    poison_env();
    let cancel = CancellationToken::new();
    let mut agent = Agent::start_with(&codex(Some("gpt-m2"), Some("low")), mock()).await.unwrap();
    let proposal = agent.propose(input("ok", 1), &cancel).await.unwrap();
    assert!(proposal.reason.contains("model=gpt-m2;effort=low;mode=read-only;images=1"), "{}", proposal.reason);
    assert_eq!(proposal.model.as_deref(), Some("gpt-m2"));
    assert_eq!(proposal.effort.as_deref(), Some("low"));
    agent.shutdown().await;

    // 未指定ならアダプターの既定（currentModelId）を実際の値として返す。
    let mut agent = Agent::start_with(&codex(None, None), mock()).await.unwrap();
    let proposal = agent.propose(input("ok", 0), &cancel).await.unwrap();
    assert!(proposal.reason.contains("mode=read-only"), "{}", proposal.reason);
    assert_eq!(proposal.model.as_deref(), Some("gpt-m1"));
    assert_eq!(proposal.effort.as_deref(), Some("high"));
    agent.shutdown().await;

    // モデルだけ指定したときは configOption の model を使う。
    let mut agent = Agent::start_with(&codex(Some("gpt-m2"), None), mock()).await.unwrap();
    let proposal = agent.propose(input("ok", 0), &cancel).await.unwrap();
    assert!(proposal.reason.contains("model=gpt-m2;"), "{}", proposal.reason);
    agent.shutdown().await;
}

#[tokio::test]
async fn permissions_other_than_own_tool_are_rejected() {
    poison_env();
    let cancel = CancellationToken::new();
    let mut agent = Agent::start_with(&claude(None, None), mock()).await.unwrap();
    assert!(agent.propose(input("denied", 0), &cancel).await.is_ok());
    let error = agent.propose(input("deniedonly", 0), &cancel).await.unwrap_err();
    assert!(error.contains("拒否") && error.contains("Bash"), "{error}");
    agent.shutdown().await;

    // Codex 形式（権限要求にツール名がない）でも自分のツールだけ許可される。
    let mut agent = Agent::start_with(&codex(None, None), mock()).await.unwrap();
    assert!(agent.propose(input("denied", 0), &cancel).await.is_ok());
    agent.shutdown().await;
}

#[tokio::test]
async fn times_out_then_restarts_and_supports_cancellation() {
    poison_env();
    let cancel = CancellationToken::new();
    let mut settings = claude(None, None);
    settings.timeout_secs = 1;
    let mut agent = Agent::start_with(&settings, mock()).await.unwrap();
    let started = Instant::now();
    let error = agent.propose(input("stall", 0), &cancel).await.unwrap_err();
    assert!(error.contains("制限時間"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(8));
    // タイムアウト後は接続を捨てて起動し直し、次のファイルを処理できる。
    assert!(agent.propose(input("ok", 0), &cancel).await.is_ok());
    agent.shutdown().await;

    let mut agent = Agent::start_with(&claude(None, None), mock()).await.unwrap();
    let signal = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        signal.cancel();
    });
    let error = agent.propose(input("stall", 0), &cancel).await.unwrap_err();
    assert_eq!(error, CANCELLED);
    agent.shutdown().await;
}

#[tokio::test]
async fn bedrock_environment_reaches_the_adapter() {
    poison_env();
    let cancel = CancellationToken::new();
    let settings = ConnectionSettings {
        provider: Provider::ClaudeBedrock,
        bedrock: BedrockSettings {
            profile: "mock-sso-profile".into(),
            region: "us-east-1".into(),
            model_ids: vec!["opaque-profile-17".into()],
            small_fast_model_id: "small-profile-1".into(),
        },
        timeout_secs: 20,
        ..Default::default()
    };
    let mut agent = Agent::start_with(&settings, mock()).await.unwrap();
    let proposal = agent.propose(input("ok", 0), &cancel).await.unwrap();
    assert!(proposal.reason.contains("images=0"));
    agent.shutdown().await;
}

#[tokio::test]
async fn start_refuses_when_the_login_check_fails() {
    // Bedrock の設定が空なら、アダプターを起動する前に拒否する。
    let settings = ConnectionSettings { provider: Provider::ClaudeBedrock, ..Default::default() };
    let launch = Launch { check_login: true, ..mock() };
    let error = Agent::start_with(&settings, launch).await.err().unwrap();
    assert!(error.contains("プロファイル"), "{error}");
}

#[tokio::test]
async fn model_catalogs_come_from_session_new() {
    poison_env();
    let catalog = load_models_with(&claude(None, None), &mock()).await.unwrap();
    assert_eq!(catalog.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["default", "haiku", "nofx"]);
    assert_eq!(catalog.models[0].efforts, ["low", "medium", "high"]);
    assert_eq!(catalog.default_model.as_deref(), Some("default"));

    let catalog = load_models_with(&codex(None, None), &mock()).await.unwrap();
    assert_eq!(catalog.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["gpt-m1", "gpt-m2"]);
    assert_eq!(catalog.models[1].efforts, ["low", "medium", "high"]);
    assert_eq!(catalog.models[1].name, "GPT-M2");
    assert_eq!(catalog.default_model.as_deref(), Some("gpt-m1"));
}

// ---------------------------------------------------------------------------
// 実機テスト（#[ignore]）: サブスクのログイン済み環境でのみ実行する。
// ---------------------------------------------------------------------------

const LIVE_PROMPT: &str = "あなたはファイル名を考える担当です。渡された内容だけを根拠に、MCP サーバー llmfr のツール propose_filename（見つからなければツール検索で探す）を 1 回だけ呼んで命名案を登録してください。\
ファイル操作や他のツールは使わないでください。書式は {日付}_{件名}（日付は yyyyMMdd、区切りは _）です。\n\n\
--- ファイルの内容 ---\n見積書\n2024年4月1日\n株式会社サンプル 御中\n件名: 事務所移転工事\n合計金額 1,250,000円";

async fn live_propose(settings: ConnectionSettings) -> RawProposal {
    let started = Instant::now();
    let mut agent = Agent::start(&settings).await.expect("start");
    let prompt = std::env::var("LLMFR_LIVE_PROMPT").unwrap_or_else(|_| LIVE_PROMPT.into());
    let proposal = agent
        .propose(ProposalInput { prompt, images: Vec::new(), visual: None }, &CancellationToken::new())
        .await
        .expect("propose");
    agent.shutdown().await;
    // 後片付け（別スレッド）が終わるのを待ってから、会話の記録が残っていないことを確かめる。
    tokio::time::sleep(Duration::from_secs(4)).await;
    if settings.provider == Provider::ChatGptSubscription {
        let home = super::codexhome::dedicated_dir().unwrap();
        let left: Vec<String> = std::fs::read_dir(&home)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("sessions") || name.contains(".sqlite") || name.starts_with("session_index"))
            .collect();
        println!("LIVE codex records left: {left:?}");
    }
    println!(
        "LIVE {:?}: name={} confidence={} model={:?} effort={:?} reason={} elapsed={:.1}s",
        settings.provider,
        proposal.name,
        proposal.confidence,
        proposal.model,
        proposal.effort,
        proposal.reason,
        started.elapsed().as_secs_f32()
    );
    assert!(!proposal.name.trim().is_empty());
    proposal
}

#[tokio::test]
#[ignore = "実機（Claude サブスク）が必要"]
async fn live_claude_subscription_haiku_low() {
    let check = check_connection(&claude(None, None)).await;
    println!("LIVE check_connection: {check:?}");
    assert!(check.ok, "{}", check.message);
    let model = std::env::var("LLMFR_LIVE_CLAUDE_MODEL").unwrap_or_else(|_| "haiku".into());
    let effort = std::env::var("LLMFR_LIVE_CLAUDE_EFFORT").unwrap_or_else(|_| "low".into());
    live_propose(claude(Some(&model), Some(&effort))).await;
}

#[tokio::test]
#[ignore = "実機（ChatGPT サブスク）が必要"]
async fn live_chatgpt_subscription_light_low() {
    let check = check_connection(&codex(None, None)).await;
    println!("LIVE check_connection: {check:?}");
    assert!(check.ok, "{}", check.message);
    let model = std::env::var("LLMFR_LIVE_CODEX_MODEL").unwrap_or_else(|_| "gpt-6-luna".into());
    live_propose(codex(Some(&model), Some("low"))).await;
}

#[tokio::test]
#[ignore = "実機（Claude サブスク）が必要"]
async fn live_load_models_claude() {
    let started = Instant::now();
    let catalog = load_models(&claude(None, None)).await.expect("load_models");
    println!("LIVE claude models ({:.1}s): default={:?}", started.elapsed().as_secs_f32(), catalog.default_model);
    for model in &catalog.models {
        println!("  {} / {} / efforts={:?}", model.id, model.name, model.efforts);
    }
    assert!(catalog.models.iter().any(|m| m.id == "haiku"));
}

#[tokio::test]
#[ignore = "実機（ChatGPT サブスク）が必要"]
async fn live_load_models_codex() {
    let started = Instant::now();
    let catalog = load_models(&codex(None, None)).await.expect("load_models");
    println!("LIVE codex models ({:.1}s): default={:?}", started.elapsed().as_secs_f32(), catalog.default_model);
    for model in &catalog.models {
        println!("  {} / {} / efforts={:?}", model.id, model.name, model.efforts);
    }
    assert!(!catalog.models.is_empty());
}
