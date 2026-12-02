//! 料金の概算。単価は 100 万トークンあたりのドル。
//!
//! - Bedrock: 実際に AWS から請求される額の概算（`global.` の推論プロファイル相当の定価が基準。
//!   `us.`・`jp.` などの地域限定の推論プロファイルは AWS の価格が 1 割高いので 1.1 倍にする）。
//! - サブスク（Claude / ChatGPT）: 同じ量を API で使った場合の額（API 換算。実際の請求ではない）。
//!   Claude のモデルは初期値があり、ChatGPT のモデルは設定で単価を入れたときだけ計算する。
//!
//! 設定の上書きは欄ごと（入力・出力・キャッシュ読込）で、空欄は初期値を使う。入力か出力の単価が
//! 決まらないモデルは金額を出さない（単価未設定）。

use crate::model::{ModelPrice, PricingSettings, Provider, TokenUsage};

/// キャッシュ作成の単価（入力の単価に対する倍率。5 分キャッシュの書き込み）。
const CACHE_WRITE_RATE: f64 = 1.25;
/// キャッシュ読込の単価が分からないときの倍率。
const CACHE_READ_RATE: f64 = 0.1;
/// 地域限定の推論プロファイルの割増。
const REGIONAL_RATE: f64 = 1.1;
const REGIONAL_PREFIXES: &[&str] = &["us.", "eu.", "jp.", "apac.", "au.", "ca.", "us-gov."];

/// Claude のモデルごとの単価（入力, 出力, キャッシュ読込）。長い名前から順に照合する。
const KNOWN: &[(&str, f64, f64, f64)] = &[
    ("claude-fable-5-2", 8.0, 40.0, 0.20),
    ("claude-fable-5-1", 10.0, 50.0, 0.25),
    ("claude-fable-5", 10.0, 50.0, 1.0),
    ("claude-opus-5-5", 4.0, 20.0, 0.20),
    ("claude-sonnet-5-5", 2.0, 10.0, 0.10),
    ("claude-sonnet-5", 2.0, 10.0, 0.20),
    ("claude-haiku-5-5", 0.10, 0.50, 0.01),
];

/// 単価が確定したもの（金額の計算に使う）。
#[derive(Clone, Debug, PartialEq)]
pub struct Rate {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
}

/// 設定画面の単価表に、Claude サブスクの行として並べるモデル（初期値のあるもの）。
pub fn claude_models() -> Vec<String> {
    KNOWN.iter().map(|(name, ..)| (*name).to_owned()).collect()
}

/// サブスクが報告するモデル名を、単価表の名前にそろえる（`claude-opus-5-5[1m]` → `claude-opus-5-5`）。
fn base_name(model: &str) -> String {
    let model = model.trim();
    let model = model.split('[').next().unwrap_or(model);
    model.trim().to_ascii_lowercase()
}

/// モデル ID（Bedrock の推論プロファイル ID・ARN も可）から、初期値の単価を作る。分からなければ None。
pub fn default_price(model_id: &str) -> Option<ModelPrice> {
    let id = base_name(model_id);
    // ARN は最後の `/` の後（推論プロファイル ID・モデル ID）を見る。
    let tail = id.rsplit('/').next().unwrap_or(&id);
    let (_, input, output, cache_read) = KNOWN.iter().find(|(name, ..)| names_model(tail, name))?;
    let rate = if REGIONAL_PREFIXES.iter().any(|p| tail.starts_with(p)) { REGIONAL_RATE } else { 1.0 };
    Some(ModelPrice {
        model_id: model_id.trim().to_owned(),
        input_usd: Some(round(input * rate)),
        output_usd: Some(round(output * rate)),
        cache_read_usd: Some(round(cache_read * rate)),
    })
}

/// `tail` がモデル `name` を指すか。前は先頭か `.`（`jp.anthropic.` など）、後ろは終わりか、
/// 版・日付・コンテキスト指定（`-v1:0`・`-20260101`・`[1m]`・`:0`・`@…`）だけを認める
/// （`claude-sonnet-5` が `claude-sonnet-5-5` や `claude-sonnet-50` に当たらないように）。
fn names_model(tail: &str, name: &str) -> bool {
    tail.match_indices(name).any(|(at, _)| {
        let before_ok = at == 0 || tail[..at].ends_with('.');
        let rest = &tail[at + name.len()..];
        let digits = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
        let after_ok = rest.is_empty()
            || rest.starts_with(['[', ':', '@'])
            || rest.strip_prefix("-v").is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
            || rest.strip_prefix('-').is_some_and(|d| {
                let date = d.split([':', '-', '[', '@']).next().unwrap_or_default();
                date.len() == 8 && digits(date)
            });
        before_ok && after_ok
    })
}

fn round(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

fn usable(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && *v >= 0.0)
}

/// 使う単価（設定の上書きを欄ごとに → 初期値）。入力・出力のどちらかが決まらなければ None。
///
/// Bedrock は設定のモデル ID そのままで引く。サブスクは報告されたモデル名を `[1m]` などを外して引く
/// （ChatGPT のモデルは初期値が無いので、設定で入れたときだけ）。
pub fn rate_for(pricing: &PricingSettings, provider: Provider, model: &str) -> Option<Rate> {
    let key = match provider {
        Provider::ClaudeBedrock => model.trim().to_owned(),
        Provider::ClaudeSubscription | Provider::ChatGptSubscription => base_name(model),
    };
    if key.is_empty() {
        return None;
    }
    let custom = pricing.prices.iter().find(|p| {
        let id = p.model_id.trim();
        id == key || (provider != Provider::ClaudeBedrock && base_name(id) == key)
    });
    let default = match provider {
        Provider::ChatGptSubscription => None,
        _ => default_price(&key),
    };
    let pick = |f: fn(&ModelPrice) -> Option<f64>| usable(custom.and_then(f)).or_else(|| usable(default.as_ref().and_then(f)));
    let input = pick(|p| p.input_usd)?;
    let output = pick(|p| p.output_usd)?;
    let cache_read = pick(|p| p.cache_read_usd).unwrap_or(input * CACHE_READ_RATE);
    Some(Rate { input, output, cache_read })
}

/// 使用量の概算（ドル）。
pub fn cost_usd(usage: &TokenUsage, rate: &Rate) -> f64 {
    let per = |tokens: u64, usd: f64| tokens as f64 * usd / 1_000_000.0;
    per(usage.input_tokens, rate.input)
        + per(usage.output_tokens, rate.output)
        + per(usage.cache_read_tokens, rate.cache_read)
        + per(usage.cache_write_tokens, rate.input * CACHE_WRITE_RATE)
}

/// ログに残す 1 行（数・モデル・金額だけ。本文・ファイル名は書かない）。
pub fn summary(kind: &str, label: &str, outcome: &str, usage: &TokenUsage) -> String {
    let label = if label.is_empty() { String::new() } else { format!(" {label}") };
    let cost = usage.usd.map_or_else(|| "単価未設定".to_owned(), |usd| format!("${usd:.4}"));
    let cost_label = if usage.api_equivalent { "API換算" } else { "概算" };
    format!(
        "{kind}{label}: 結果={outcome} モデル={} 呼び出し={} 入力={} 出力={} キャッシュ作成={} キャッシュ読込={} {cost_label}={cost}",
        usage.model, usage.calls, usage.input_tokens, usage.output_tokens, usage.cache_write_tokens, usage.cache_read_tokens
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(id: &str, input: Option<f64>, output: Option<f64>) -> ModelPrice {
        ModelPrice { model_id: id.into(), input_usd: input, output_usd: output, cache_read_usd: None }
    }

    #[test]
    fn default_prices_follow_model_and_region() {
        let p = default_price("global.anthropic.claude-opus-5-5").unwrap();
        assert_eq!((p.input_usd, p.output_usd, p.cache_read_usd), (Some(4.0), Some(20.0), Some(0.2)));
        let p = default_price("jp.anthropic.claude-sonnet-5-5").unwrap();
        assert_eq!((p.input_usd, p.output_usd), (Some(2.2), Some(11.0)));
        let p = default_price("anthropic.claude-sonnet-5").unwrap();
        assert_eq!((p.input_usd, p.output_usd), (Some(2.0), Some(10.0)));
        let p = default_price("arn:aws:bedrock:us-east-1:123456789012:inference-profile/us.anthropic.claude-haiku-5-5").unwrap();
        assert_eq!((p.input_usd, p.output_usd), (Some(0.11), Some(0.55)));
        assert!(default_price("anthropic.claude-opus-4-8").is_none());
        assert!(default_price("anthropic.claude-sonnet-50").is_none());
        assert!(default_price("anthropic.claude-sonnet-5-6").is_none());
        assert!(default_price("xclaude-opus-5-5").is_none());
        assert_eq!(default_price("anthropic.claude-sonnet-5-20260101-v1:0").unwrap().input_usd, Some(2.0));
        assert_eq!(default_price("anthropic.claude-opus-5-5-v1:0").unwrap().input_usd, Some(4.0));
        assert!(default_price("arn:aws:bedrock:us-east-1:123456789012:application-inference-profile/abc").is_none());
        // サブスクが報告する名前（[1m] 付き）も引ける。
        assert_eq!(default_price("claude-fable-5-2[1m]").unwrap().input_usd, Some(8.0));
    }

    #[test]
    fn rates_merge_overrides_per_field() {
        let mut pricing = PricingSettings { prices: vec![
            price("m", Some(1.0), Some(2.0)),
            price("global.anthropic.claude-opus-5-5", None, Some(30.0)),
            price("gpt-x", Some(1.5), None),
            price("gpt-y", Some(1.0), Some(8.0)),
            price("claude-sonnet-5-5", Some(3.0), None),
        ], ..Default::default() };
        let bedrock = Provider::ClaudeBedrock;
        assert_eq!(rate_for(&pricing, bedrock, " m ").unwrap(), Rate { input: 1.0, output: 2.0, cache_read: 0.1 });
        // 出力だけ上書きしたときは、入力・キャッシュ読込は初期値。
        assert_eq!(rate_for(&pricing, bedrock, "global.anthropic.claude-opus-5-5").unwrap(), Rate { input: 4.0, output: 30.0, cache_read: 0.2 });
        assert!(rate_for(&pricing, bedrock, "unknown").is_none());
        // ChatGPT は初期値が無いので、片方だけの入力では単価未設定（0 円にしない）。
        let gpt = Provider::ChatGptSubscription;
        assert!(rate_for(&pricing, gpt, "gpt-x").is_none());
        assert_eq!(rate_for(&pricing, gpt, "gpt-y").unwrap().cache_read, 0.1);
        assert!(rate_for(&pricing, gpt, "claude-opus-5-5").is_none());
        // Claude サブスクは [1m] を外して引き、上書きのない欄は初期値。
        let claude = Provider::ClaudeSubscription;
        assert_eq!(rate_for(&pricing, claude, "claude-sonnet-5-5[1m]").unwrap(), Rate { input: 3.0, output: 10.0, cache_read: 0.1 });
        assert_eq!(rate_for(&pricing, claude, "claude-opus-5-5").unwrap().input, 4.0);
        // 負の値・NaN は使わない。
        pricing.prices = vec![ModelPrice { model_id: "claude-opus-5-5".into(), input_usd: Some(-1.0), output_usd: Some(f64::NAN), cache_read_usd: None }];
        assert_eq!(rate_for(&pricing, claude, "claude-opus-5-5").unwrap().output, 20.0);
    }

    #[test]
    fn cost_counts_cache_reads_and_writes() {
        let usage = TokenUsage {
            input_tokens: 1_000_000,
            output_tokens: 500_000,
            cache_read_tokens: 1_000_000,
            cache_write_tokens: 1_000_000,
            ..Default::default()
        };
        let usd = cost_usd(&usage, &Rate { input: 4.0, output: 20.0, cache_read: 0.2 });
        assert!((usd - (4.0 + 10.0 + 0.2 + 5.0)).abs() < 1e-9, "{usd}");
    }
}
