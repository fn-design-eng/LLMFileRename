// 版（通常版・Business 版）の違い。Business 版（Amazon Bedrock 専用）は `vite build --mode business` でビルドし、
// 画面にサブスク接続を出さない（本体側でも、Business 版の exe にはサブスク接続のコードが入らない）。

import type { Provider } from "./types";

/** この画面が Business 版（Amazon Bedrock 専用）としてビルドされたか。 */
export const BUSINESS: boolean = __BUSINESS__;

/** 製品名（タイトルバー・バージョン情報）。 */
export const PRODUCT_NAME = BUSINESS ? "LLMFileRename Business" : "LLMFileRename";

/** 選べる接続先。 */
export const PROVIDERS: Provider[] = BUSINESS ? ["claudeBedrock"] : ["claudeSubscription", "claudeBedrock", "chatGptSubscription"];

/** バージョン情報の説明文。 */
export const PRODUCT_DESCRIPTION = BUSINESS
  ? "LLM（Amazon Bedrock 上の Claude）で、ファイルの中身に応じて自動的にファイル名を付け直します。\nAmazon Bedrock 専用の版です。サブスク接続（Claude・ChatGPT）には対応していません。"
  : "LLM（ChatGPT / Claude / Amazon Bedrock 上の Claude）で、ファイルの中身に応じて自動的にファイル名を付け直します。";
