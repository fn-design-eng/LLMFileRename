# LLMFileRename

ファイルの中身を LLM（Claude・ChatGPT）に読ませ、ユーザーが決めたルールに沿ってファイル名を付け直す Windows 用アプリです。

## 2 つの版

| 版 | exe | 接続先 | 想定 |
|---|---|---|---|
| 通常版 | `LLMFileRename.exe` | Claude サブスク・ChatGPT サブスク | 個人での利用 |
| Business 版 | `LLMFileRenameBusiness.exe` | Amazon Bedrock だけ | 会社での利用 |

通常版には Amazon Bedrock の、Business 版にはサブスク接続のコードが入っていません（画面にも出ません）。Business 版は、社外秘の資料を誤ってサブスク接続で送ることがないようにするための版です。
機能は、接続まわりを除いて 2 つの版で同じで、バージョン番号も共通です。設定・履歴は版ごとに別のフォルダに保存されるので、1 台の PC に両方を入れても混ざりません。
通常版では、以前の開発版で接続先を Amazon Bedrock にしていた場合、Claude サブスクに切り替わります（Bedrock の設定は消さずに残します）。
Business 版を初めて起動したとき、通常版（または以前の開発版）の設定があれば、Amazon Bedrock の設定・料金の設定・ルールのプリセット・履歴を 1 回だけ取り込みます（サブスクの設定は取り込みません）。

## できること

- PDF・Word・Excel・PowerPoint・テキスト・DXF・DWG・画像（TIFF・PNG・JPEG・BMP・GIF・WebP）の中身をアプリで取り出し、LLM に命名案を作らせます。
- 命名ルール（例: `{日付}_{取引先}_{書類の種類}_{件名}`）、日付の形式、追加の指示、命名例をプリセットとして保存できます。
- 命名案は一覧で確認・編集してから実行します。実行した内容は履歴に残り、元に戻せます。
- 操作の説明は、本体の「ヘルプ(H)」（F1）と、配布アーカイブに入っている使い方ガイド（A4 1 枚）にあります。

## LLM の接続

サブスク接続では、アプリ → ACP（Agent Client Protocol）→ LLM → MCP（Model Context Protocol）→ アプリ の経路で命名案を受け取ります。Amazon Bedrock は、アプリから直接呼び出します（Node.js・アダプターは不要です）。
LLM に渡すのはアプリが取り出した本文と画像だけで、LLM にはファイル操作を許可しません（画像ファイル・PDF では、LLM がアプリのツールでページや一部の範囲を画像で見ることはできます。読み取りだけです）。

| 接続先 | 必要なもの | 料金 |
|---|---|---|
| Claude サブスク | Node.js、`npm install -g @agentclientprotocol/claude-agent-acp`、Claude Code へのサインイン（`claude auth status` で確認） | サブスクの利用枠 |
| ChatGPT サブスク | Node.js、`npm install -g @agentclientprotocol/codex-acp`、Codex CLI への ChatGPT サインイン（`codex login status` で確認） | サブスクの利用枠 |
| Claude（Amazon Bedrock） | AWS CLI v2 と、Bedrock を使える AWS プロファイル（SSO なら `aws sso login --profile <名前>` でログイン）。モデル ID には推論プロファイル ID（`global.anthropic.…` など）や ARN も使えます | AWS の利用料 |

サブスク接続では API キーの環境変数をアダプターに渡さず、サインイン方式がサブスクであることを確認してから実行します。

使用トークン数と金額の目安を、詳細ペインとステータスバーに表示します。Bedrock は概算の料金、サブスクは同じ量を API で使った場合の「API 換算」（参考。実際の請求ではありません）です。為替レートと単価は、接続の設定の「料金の表示」で変えられます。

## 起動

`LLMFileRename.exe`（Business 版は `LLMFileRenameBusiness.exe`）と同じフォルダに `pdfium.dll` を置きます（PDF の読み取りに使います）。

## 開発

Rust（MSVC）、Node.js 22 以降、WebView2 を使います。

```powershell
npm ci
npm run tauri dev
```

Business 版は、Cargo の feature を `subscription`（既定）から `bedrock` に替え、`src-tauri/tauri.business.conf.json` を重ねてビルドします。

```powershell
npm run tauri dev -- --config src-tauri/tauri.business.conf.json -- --no-default-features --features bedrock
```

テストは `cargo test`（`src-tauri` で実行。Business 版は `cargo test --no-default-features --features bedrock`）と `npm test` です。配布アーカイブは `pwsh tools\package.ps1` で 2 つの版の分を作ります。PDF のテストには環境変数 `LLMFR_PDFIUM_DLL` に pdfium.dll の絶対パスを設定します。
