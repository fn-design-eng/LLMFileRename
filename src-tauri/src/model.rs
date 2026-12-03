//! 画面（TypeScript）とやり取りする共通の型。
//! フィールド名は camelCase で JSON 化する。`src/types.ts` と対応させること。

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// 接続設定
// ---------------------------------------------------------------------------

/// LLM の接続先。サブスク接続では API キーを使わない。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    /// Claude Code にサインインしたサブスク（claude.ai）アカウント。
    #[default]
    ClaudeSubscription,
    /// Claude Code の Amazon Bedrock 接続（AWS SSO プロファイル）。
    ClaudeBedrock,
    /// Codex CLI にサインインした ChatGPT アカウント。
    ChatGptSubscription,
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BedrockSettings {
    /// AWS CLI の SSO プロファイル名。
    pub profile: String,
    pub region: String,
    /// 利用を許可されたモデル ID（推論プロファイル ID・ARN も可）。
    pub model_ids: Vec<String>,
    /// Claude Code の補助処理（タイトル生成など）に使うモデル ID（直結にしてからは使っていない。前の設定を保つため残す）。
    pub small_fast_model_id: String,
    /// 前の版（dev14〜15）の為替レート・単価。読み込み時に `ConnectionSettings::pricing` へ移す（保存はしない）。
    #[serde(skip_serializing)]
    pub usd_jpy: Option<f64>,
    #[serde(skip_serializing)]
    pub prices: Option<Vec<ModelPrice>>,
}

/// 料金の表示（Bedrock の概算料金・サブスクの API 換算）に使う設定。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PricingSettings {
    /// 為替レート（1 ドルあたりの円）。
    pub usd_jpy: f64,
    /// 単価の上書き（モデル ID ごと）。無いモデル・空欄は初期値（`llm::pricing`）を使う。
    pub prices: Vec<ModelPrice>,
}

impl Default for PricingSettings {
    fn default() -> Self {
        Self { usd_jpy: 160.0, prices: Vec::new() }
    }
}

/// モデルの単価（100 万トークンあたりのドル）。None は初期値を使う（初期値も無ければ単価未設定）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelPrice {
    pub model_id: String,
    pub input_usd: Option<f64>,
    pub output_usd: Option<f64>,
    /// キャッシュ読み込みの単価。None は初期値、それも無ければ入力の 0.1 倍。
    pub cache_read_usd: Option<f64>,
}

/// 1 ファイル分のトークン使用量。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TokenUsage {
    pub model: String,
    /// 応答を受け取った呼び出しの回数。
    pub calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_read_tokens: u64,
    /// 概算の金額（ドル）。単価が分からないモデルは None。
    pub usd: Option<f64>,
    /// サブスク接続の API 換算（実際の請求ではない）なら true。Bedrock は false（概算料金）。
    pub api_equivalent: bool,
}

/// 聞き直しでモデルが変わったときも、両方のモデル名を重ねずに残す（`a+b` の形。空の名前は無視）。
fn join_models(a: &str, b: &str) -> String {
    let mut names: Vec<&str> = Vec::new();
    for name in a.split('+').chain(b.split('+')) {
        let name = name.trim();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names.join("+")
}

impl TokenUsage {
    /// 聞き直しの分などを足し合わせる。金額は両方わかるときだけ足す。
    pub fn merge(total: Option<TokenUsage>, more: Option<TokenUsage>) -> Option<TokenUsage> {
        match (total, more) {
            (None, more) => more,
            (total, None) => total,
            (Some(a), Some(b)) => Some(TokenUsage {
                model: join_models(&a.model, &b.model),
                calls: a.calls + b.calls,
                input_tokens: a.input_tokens + b.input_tokens,
                output_tokens: a.output_tokens + b.output_tokens,
                cache_write_tokens: a.cache_write_tokens + b.cache_write_tokens,
                cache_read_tokens: a.cache_read_tokens + b.cache_read_tokens,
                usd: a.usd.zip(b.usd).map(|(x, y)| x + y),
                api_equivalent: a.api_equivalent || b.api_equivalent,
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConnectionSettings {
    pub provider: Provider,
    /// アダプターの一覧にあるモデルの値。None はアダプターの既定。
    pub model: Option<String>,
    /// 推論強度（low / medium / high / xhigh / max など）。None はモデル既定。
    pub effort: Option<String>,
    pub bedrock: BedrockSettings,
    /// 料金の表示（為替レート・単価）。
    pub pricing: PricingSettings,
    /// 1 ファイルあたりの制限時間（秒）。
    pub timeout_secs: u64,
    /// LLM に送る本文の最大文字数。
    pub max_chars: usize,
    /// 文字のない PDF ページなどで送る画像の最大枚数。
    pub max_images: usize,
    /// 同時に処理するファイル数。
    pub concurrency: usize,
    /// 接続先ごとの規定のモデル・推論強度（起動時にツールバーで選ばれる値）。
    /// 上の `model` / `effort` は今回の実行で使う値で、画面がこの規定値から作る。
    pub defaults: ProviderDefaults,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelPreference {
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// キー名は `Provider` の JSON 表記と同じにしてある（画面で `defaults[provider]` と引ける）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProviderDefaults {
    pub claude_subscription: ModelPreference,
    pub claude_bedrock: ModelPreference,
    pub chat_gpt_subscription: ModelPreference,
}

impl Default for ConnectionSettings {
    fn default() -> Self {
        Self {
            provider: Provider::default(),
            model: None,
            effort: None,
            bedrock: BedrockSettings::default(),
            pricing: PricingSettings::default(),
            timeout_secs: 120,
            max_chars: 6000,
            max_images: 2,
            concurrency: 2,
            defaults: ProviderDefaults::default(),
        }
    }
}

impl ConnectionSettings {
    /// 版に合わない接続先を直す（通常版はサブスクだけ、Business 版は Bedrock だけ）。
    pub fn restrict_to_edition(&mut self) {
        #[cfg(feature = "subscription")]
        self.restrict_to_subscription();
        #[cfg(feature = "bedrock")]
        self.restrict_to_bedrock();
    }

    /// 通常版（サブスク接続専用）: 接続先が Bedrock なら Claude サブスクに切り替える。
    /// Bedrock の欄は消さない（Business 版を初めて起動したときに、ここから取り込めるように）。
    #[cfg(feature = "subscription")]
    pub fn restrict_to_subscription(&mut self) {
        if self.provider == Provider::ClaudeBedrock {
            self.provider = Provider::ClaudeSubscription;
            self.model = self.defaults.claude_subscription.model.clone();
            self.effort = self.defaults.claude_subscription.effort.clone();
        }
    }

    /// Business 版（Amazon Bedrock 専用）: 接続先を Bedrock に固定し、サブスクの選択を消す。
    /// 設定ファイルを書き換えられても、サブスク接続の設定を持ち込ませない。
    #[cfg(feature = "bedrock")]
    pub fn restrict_to_bedrock(&mut self) {
        if self.provider != Provider::ClaudeBedrock {
            self.provider = Provider::ClaudeBedrock;
            self.model = self.defaults.claude_bedrock.model.clone();
            self.effort = self.defaults.claude_bedrock.effort.clone();
        }
        self.defaults.claude_subscription = ModelPreference::default();
        self.defaults.chat_gpt_subscription = ModelPreference::default();
    }

    /// 前の版の保存形式を整える（Bedrock の欄にあった為替レート・単価を `pricing` へ移す）。
    pub fn migrate(&mut self) {
        if let Some(rate) = self.bedrock.usd_jpy.take() {
            if rate > 0.0 && rate <= 10_000.0 {
                self.pricing.usd_jpy = rate;
            }
        }
        if let Some(prices) = self.bedrock.prices.take() {
            if self.pricing.prices.is_empty() {
                self.pricing.prices = prices.into_iter().filter_map(migrate_old_price).collect();
            }
        }
    }
}

/// 前の版の単価を整える。前の版は片方だけ入力すると、もう片方に初期値（無ければ 0）を補って保存していた。
/// 初期値と同じ値は空欄（初期値を使う）に戻し、初期値の無い欄の 0 も補ったものとみなして空欄にする
/// （0 のまま残すと、その分が無料として計算されてしまう）。
fn migrate_old_price(mut price: ModelPrice) -> Option<ModelPrice> {
    let default = crate::llm::default_prices(std::slice::from_ref(&price.model_id)).pop().flatten();
    let clean = |value: Option<f64>, default: Option<f64>| match (value, default) {
        (Some(v), Some(d)) if (v - d).abs() < 1e-9 => None,
        (Some(0.0), None) => None,
        (value, _) => value,
    };
    price.input_usd = clean(price.input_usd, default.as_ref().and_then(|d| d.input_usd));
    price.output_usd = clean(price.output_usd, default.as_ref().and_then(|d| d.output_usd));
    price.cache_read_usd = None;
    (price.input_usd.is_some() || price.output_usd.is_some()).then_some(price)
}

/// アダプターから取得したモデルと推論強度の選択肢。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalog {
    pub models: Vec<ModelChoice>,
    pub default_model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
    /// アダプターに渡す値。
    pub id: String,
    pub name: String,
    pub description: String,
    /// このモデルで選べる推論強度（空ならモデル既定のみ）。
    pub efforts: Vec<String>,
}

/// ログイン状態の確認結果。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionCheck {
    pub ok: bool,
    /// 画面に出す説明（日本語）。
    pub message: String,
}

// ---------------------------------------------------------------------------
// ルール・プリセット
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RulePreset {
    pub id: String,
    pub name: String,
    pub description: String,
    /// 命名の書式。例 `{日付}_{取引先}_{件名}`。波括弧の項目は LLM に埋めさせる。
    pub template: String,
    /// `{日付}` の形式。例 `yyyyMMdd`。
    pub date_format: String,
    /// 日付が中身から読み取れないときの扱い。
    pub date_fallback: DateFallback,
    /// 項目を区切る文字（書式と一緒に LLM に伝える）。
    pub separator: String,
    /// 拡張子を除いたファイル名の最大文字数。
    pub max_length: usize,
    /// 空白を区切り文字に置き換えるか。
    pub replace_spaces: bool,
    /// LLM への追加の指示（自由記述）。
    pub instructions: String,
    pub examples: Vec<NamingExample>,
}

impl Default for RulePreset {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            template: "{日付}_{件名}".into(),
            date_format: "yyyyMMdd".into(),
            date_fallback: DateFallback::Modified,
            separator: "_".into(),
            max_length: 80,
            replace_spaces: true,
            instructions: String::new(),
            examples: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DateFallback {
    /// ファイルの更新日時を使う。
    #[default]
    Modified,
    /// 日付の項目を省く。
    Omit,
    /// `日付不明` と書く。
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NamingExample {
    /// どんな中身のファイルか（短い説明）。
    pub content: String,
    /// そのときのファイル名（拡張子なし）。
    pub filename: String,
}

// ---------------------------------------------------------------------------
// ファイルと中身
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Pdf,
    Word,
    Excel,
    PowerPoint,
    Text,
    Dxf,
    Dwg,
    /// 画像ファイル（TIFF・PNG・JPEG・BMP・GIF・WebP）。画像のまま LLM に送る。
    Image,
    Unsupported,
}

/// 一覧に追加したファイル。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub id: String,
    /// 絶対パス。
    pub path: String,
    pub name: String,
    /// 先頭のドットなし・小文字。拡張子がなければ空。
    pub extension: String,
    pub kind: FileKind,
    pub size: u64,
    /// 更新日時（ローカル時刻、RFC 3339）。
    pub modified: Option<String>,
    /// ファイルの実体（ボリューム番号とファイル番号）。リネーム時に同じファイルかを確かめる。
    #[serde(default)]
    pub file_key: Option<String>,
}

/// アプリが取り出したファイルの中身。LLM にはこれだけを渡す。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedContent {
    /// 取り出した本文（`max_chars` で切り詰め済み）。
    pub text: String,
    /// 切り詰めたか。
    pub truncated: bool,
    /// 文書のプロパティ・表題欄の属性値など（キーと値）。
    pub metadata: Vec<MetaField>,
    /// 文字が取れないページなどの画像（PNG）。画面には返さない。
    #[serde(skip)]
    pub images: Vec<Vec<u8>>,
    /// 画像の枚数（画面表示用）。
    pub image_count: usize,
    /// 読み取り時の注意（例: 「3ページ目は文字がないため画像で送ります」）。
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaField {
    pub key: String,
    pub value: String,
}

// ---------------------------------------------------------------------------
// 命名案と実行結果
// ---------------------------------------------------------------------------

/// LLM が MCP で登録した命名案。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub file_id: String,
    /// 拡張子を除いた新しい名前（アプリで禁止文字を除去済み）。
    pub stem: String,
    /// 拡張子を含む新しいファイル名。
    pub new_name: String,
    /// 命名の根拠（LLM の説明）。
    pub reason: String,
    /// 0.0〜1.0 の確からしさ（LLM の自己申告）。
    pub confidence: f32,
    /// ACP が報告した実際のモデル。
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// 処理の進み具合（イベント `rename://progress` で画面に送る）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
// rename_all は要素名（status の値）だけに効くので、中の項目名は rename_all_fields で camelCase にする。
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "status")]
#[allow(clippy::large_enum_variant)] // イベントとしてすぐ JSON にするだけなので Box にしない
pub enum FileProgress {
    Extracting { file_id: String },
    Waiting { file_id: String },
    Proposed { file_id: String, proposal: Proposal, content: ExtractedContent, usage: Option<TokenUsage> },
    Failed { file_id: String, message: String, usage: Option<TokenUsage> },
}

/// 実行する 1 件のリネーム（画面で編集・承認したもの）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameRequest {
    pub file_id: String,
    pub path: String,
    /// 拡張子を含む新しいファイル名（フォルダは変えない）。
    pub new_name: String,
    /// 一覧に追加したときのファイルの実体（`FileEntry::file_key`）。違うファイルなら変えない。
    #[serde(default)]
    pub file_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameOutcome {
    pub file_id: String,
    pub from: String,
    /// 実際の新しいパス（重複回避の連番を含む）。失敗時は None。
    pub to: Option<String>,
    pub error: Option<String>,
}

/// 元に戻すための履歴（1 回の実行分）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameBatch {
    pub id: String,
    /// 実行日時（RFC 3339）。
    pub executed_at: String,
    pub preset_name: String,
    pub entries: Vec<RenamedPair>,
    /// 元に戻したか。
    pub undone: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenamedPair {
    pub from: String,
    pub to: String,
    /// リネームしたファイルの実体（取り消すときに同じファイルかを確かめる。古い履歴には無い）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_key: Option<String>,
    /// 元に戻すが途中で失敗して `to` を一時名に書き換えたとき、一覧に出ているリネーム後のパス。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 画面（src/types.ts）が期待する JSON の形になっているか。
    #[test]
    fn progress_event_uses_camel_case_fields() {
        let usage = TokenUsage { model: "m".into(), calls: 2, input_tokens: 10, output_tokens: 3, usd: Some(0.5), ..Default::default() };
        let value = serde_json::to_value(FileProgress::Failed {
            file_id: "f1".into(),
            message: "x".into(),
            usage: Some(usage),
        })
        .unwrap();
        assert_eq!(
            value,
            serde_json::json!({"status": "failed", "fileId": "f1", "message": "x", "usage": {
                "model": "m", "calls": 2, "inputTokens": 10, "outputTokens": 3,
                "cacheWriteTokens": 0, "cacheReadTokens": 0, "usd": 0.5, "apiEquivalent": false
            }})
        );
        // 前の版の設定（為替レートなし）を読むと、既定の 160 円になる。
        let mut old: ConnectionSettings = serde_json::from_str(r#"{"bedrock":{"profile":"p","region":"r","modelIds":["m"]}}"#).unwrap();
        old.migrate();
        assert_eq!(old.pricing.usd_jpy, 160.0);
        assert!(old.pricing.prices.is_empty());
        // dev14〜15 の形（Bedrock の欄の為替レート・単価）は pricing へ移し、Bedrock の欄には保存しない。
        let mut old: ConnectionSettings = serde_json::from_str(
            r#"{"bedrock":{"profile":"p","usdJpy":150,"prices":[
                {"modelId":"m","inputUsd":1,"outputUsd":2},
                {"modelId":"n","inputUsd":0,"outputUsd":3},
                {"modelId":"global.anthropic.claude-opus-5-5","inputUsd":4,"outputUsd":25},
                {"modelId":"global.anthropic.claude-sonnet-5-5","inputUsd":2,"outputUsd":10}]}}"#,
        )
        .unwrap();
        old.migrate();
        assert_eq!(old.pricing.usd_jpy, 150.0);
        let prices = &old.pricing.prices;
        assert_eq!(prices.len(), 3, "{prices:?}");
        assert_eq!((prices[0].input_usd, prices[0].output_usd), (Some(1.0), Some(2.0)));
        // 初期値の無いモデルの 0 は、前の版が補った値とみなして空欄に戻す。
        assert_eq!((prices[1].input_usd, prices[1].output_usd), (None, Some(3.0)));
        // 初期値と同じ欄は空欄（初期値）に戻し、初期値と同じだけの行は消す。
        assert_eq!((prices[2].input_usd, prices[2].output_usd), (None, Some(25.0)));
        let saved = serde_json::to_value(&old).unwrap();
        assert!(saved["bedrock"].get("usdJpy").is_none() && saved["bedrock"].get("prices").is_none());
        let merged = TokenUsage::merge(
            Some(TokenUsage { calls: 1, input_tokens: 5, usd: Some(0.1), ..Default::default() }),
            Some(TokenUsage { calls: 1, input_tokens: 7, usd: None, ..Default::default() }),
        )
        .unwrap();
        assert_eq!((merged.calls, merged.input_tokens, merged.usd), (2, 12, None));
        // 聞き直しでモデルが変わっても、モデル名を重ねずに残す。
        let merged = TokenUsage::merge(
            Some(TokenUsage { model: "a".into(), ..Default::default() }),
            Some(TokenUsage { model: "a+b".into(), ..Default::default() }),
        )
        .unwrap();
        assert_eq!(merged.model, "a+b");
        assert_eq!(join_models("", "b"), "b");
        let defaults = serde_json::to_value(ProviderDefaults::default()).unwrap();
        for provider in [Provider::ClaudeSubscription, Provider::ClaudeBedrock, Provider::ChatGptSubscription] {
            let key = serde_json::to_value(provider).unwrap();
            assert!(defaults.get(key.as_str().unwrap()).is_some(), "{key}");
        }
        let value = serde_json::to_value(FileProgress::Extracting { file_id: "f2".into() }).unwrap();
        assert_eq!(value, serde_json::json!({"status": "extracting", "fileId": "f2"}));
    }
}
