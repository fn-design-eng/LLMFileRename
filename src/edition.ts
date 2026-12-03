// 版（通常版・Business 版）の違い。通常版はサブスク接続専用、Business 版（`vite build --mode business`）は
// Amazon Bedrock 専用で、使わない側の接続は画面に出さない（本体の exe にも、使わない側の接続のコードは入らない）。

import type { Provider } from "./types";

/** この画面が Business 版（Amazon Bedrock 専用）としてビルドされたか。 */
export const BUSINESS: boolean = __BUSINESS__;

/** 製品名（タイトルバー・バージョン情報）。 */
export const PRODUCT_NAME = BUSINESS ? "LLMFileRename Business" : "LLMFileRename";

/** 選べる接続先。 */
export const PROVIDERS: Provider[] = BUSINESS ? ["claudeBedrock"] : ["claudeSubscription", "chatGptSubscription"];

/** バージョン情報の説明文。 */
export const PRODUCT_DESCRIPTION = BUSINESS
  ? "LLM（Amazon Bedrock 上の Claude）で、ファイルの中身に応じて自動的にファイル名を付け直します。\nAmazon Bedrock 専用の版です。サブスク接続（Claude・ChatGPT）には対応していません。"
  : "LLM（Claude・ChatGPT のサブスク）で、ファイルの中身に応じて自動的にファイル名を付け直します。\nAmazon Bedrock は LLMFileRename Business で使えます。";
