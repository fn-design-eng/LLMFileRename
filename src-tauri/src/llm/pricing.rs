//! Bedrock の概算料金。単価は 100 万トークンあたりのドル。
//!
//! 初期値は Claude API の定価を基準にしたもの（`global.` の推論プロファイル相当）。`us.`・`jp.` などの
//! 地域限定の推論プロファイルは AWS の価格が 1 割高いので 1.1 倍にする。設定で上書きできる。
//! キャッシュの単価は入力の単価から概算する（このアプリはキャッシュを指定しないので、通常は 0 トークン）。

use crate::model::{ConnectionSettings, ModelPrice, TokenUsage};

/// キャッシュ読み込み・作成の単価（入力の単価に対する倍率の概算）。
const CACHE_READ_RATE: f64 = 0.1;
const CACHE_WRITE_RATE: f64 = 1.25;
/// 地域限定の推論プロファイルの割増。
const REGIONAL_RATE: f64 = 1.1;
const REGIONAL_PREFIXES: &[&str] = &["us.", "eu.", "jp.", "apac.", "au.", "ca.", "us-gov."];

/// モデルの種類ごとの単価（入力, 出力）。長い名前から順に照合する。
const KNOWN: &[(&str, f64, f64)] = &[
    ("claude-fable-5-2", 8.0, 40.0),
    ("claude-fable-5-1", 10.0, 50.0),
    ("claude-fable-5", 10.0, 50.0),
    ("claude-opus-5-5", 4.0, 20.0),
    ("claude-sonnet-5-5", 2.0, 10.0),
    ("claude-sonnet-5", 2.0, 10.0),
    ("claude-haiku-5-5", 0.10, 0.50),
];

/// モデル ID（推論プロファイル ID・ARN も可）から、初期値の単価を作る。分からなければ None。
pub fn default_price(model_id: &str) -> Option<ModelPrice> {
    let id = model_id.trim().to_ascii_lowercase();
    // ARN は最後の `/` の後（推論プロファイル ID・モデル ID）を見る。
    let tail = id.rsplit('/').next().unwrap_or(&id);
    let (_, input, output) = KNOWN.iter().find(|(name, _, _)| {
        tail.find(name).is_some_and(|at| {
            // `claude-sonnet-5` が `claude-sonnet-5-5` に当たらないよう、直後が数字の続きでないことを確かめる。
            let rest = &tail[at + name.len()..];
            !rest.starts_with('-') || !rest[1..].starts_with(|c: char| c.is_ascii_digit())
        })
    })?;
    let rate = if REGIONAL_PREFIXES.iter().any(|p| tail.starts_with(p)) { REGIONAL_RATE } else { 1.0 };
    Some(ModelPrice { model_id: model_id.trim().to_owned(), input_usd: round(input * rate), output_usd: round(output * rate) })
}

fn round(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

/// 使う単価（設定の上書き → 初期値）。
pub fn price_for(settings: &ConnectionSettings, model_id: &str) -> Option<ModelPrice> {
    let id = model_id.trim();
    settings
        .bedrock
        .prices
        .iter()
        .find(|p| p.model_id.trim() == id && p.input_usd >= 0.0 && p.output_usd >= 0.0)
        .cloned()
        .or_else(|| default_price(id))
}

/// 使用量の概算（ドル）。
pub fn cost_usd(usage: &TokenUsage, price: &ModelPrice) -> f64 {
    let per = |tokens: u64, usd: f64| tokens as f64 * usd / 1_000_000.0;
    per(usage.input_tokens, price.input_usd)
        + per(usage.output_tokens, price.output_usd)
        + per(usage.cache_read_tokens, price.input_usd * CACHE_READ_RATE)
        + per(usage.cache_write_tokens, price.input_usd * CACHE_WRITE_RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_prices_follow_model_and_region() {
        let p = default_price("global.anthropic.claude-opus-5-5").unwrap();
        assert_eq!((p.input_usd, p.output_usd), (4.0, 20.0));
        let p = default_price("jp.anthropic.claude-sonnet-5-5").unwrap();
        assert_eq!((p.input_usd, p.output_usd), (2.2, 11.0));
        let p = default_price("anthropic.claude-sonnet-5").unwrap();
        assert_eq!((p.input_usd, p.output_usd), (2.0, 10.0));
        let p = default_price("arn:aws:bedrock:us-east-1:123456789012:inference-profile/us.anthropic.claude-haiku-5-5").unwrap();
        assert_eq!((p.input_usd, p.output_usd), (0.11, 0.55));
        assert!(default_price("anthropic.claude-opus-4-8").is_none());
        assert!(default_price("arn:aws:bedrock:us-east-1:123456789012:application-inference-profile/abc").is_none());
    }

    #[test]
    fn settings_override_defaults_and_cost_is_computed() {
        let mut settings = ConnectionSettings::default();
        settings.bedrock.prices = vec![ModelPrice { model_id: "m".into(), input_usd: 1.0, output_usd: 2.0 }];
        assert_eq!(price_for(&settings, " m ").unwrap().output_usd, 2.0);
        assert_eq!(price_for(&settings, "global.anthropic.claude-opus-5-5").unwrap().input_usd, 4.0);
        assert!(price_for(&settings, "unknown").is_none());
        let usage = TokenUsage { input_tokens: 1_000_000, output_tokens: 500_000, cache_read_tokens: 1_000_000, ..Default::default() };
        let usd = cost_usd(&usage, &ModelPrice { model_id: "m".into(), input_usd: 4.0, output_usd: 20.0 });
        assert!((usd - (4.0 + 10.0 + 0.4)).abs() < 1e-9, "{usd}");
    }
}
