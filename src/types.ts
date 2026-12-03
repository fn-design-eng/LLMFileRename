// src-tauri/src/model.rs と対応する型（camelCase JSON）

export type Provider = "claudeSubscription" | "claudeBedrock" | "chatGptSubscription";

export interface BedrockSettings {
  profile: string;
  region: string;
  modelIds: string[];
  smallFastModelId: string;
}

/** 料金表示の設定（接続先共通） */
export interface PricingSettings {
  /** 1 ドルあたりの円（既定 160） */
  usdJpy: number;
  /** 単価の上書き（モデル ID ごと。null の欄は初期値を使う） */
  prices: ModelPrice[];
}

/** モデルの単価（100 万トークンあたり、ドル）。null は初期値を使う。 */
export interface ModelPrice {
  modelId: string;
  inputUsd: number | null;
  outputUsd: number | null;
  cacheReadUsd: number | null;
}

/** トークン使用量。usd は概算のドル額で、単価が分からないモデルは null。apiEquivalent は、サブスクの API 換算（実際の請求ではない）。 */
export interface TokenUsage {
  model: string;
  calls: number;
  inputTokens: number;
  outputTokens: number;
  cacheWriteTokens: number;
  cacheReadTokens: number;
  usd: number | null;
  apiEquivalent: boolean;
}

export interface ModelDefault {
  model: string | null;
  effort: string | null;
}

/** 接続先ごとの規定（起動時に選ばれるモデルと推論強度） */
export type ProviderDefaults = Record<Provider, ModelDefault>;

export interface ConnectionSettings {
  provider: Provider;
  model: string | null;
  effort: string | null;
  defaults: ProviderDefaults;
  bedrock: BedrockSettings;
  pricing: PricingSettings;
  timeoutSecs: number;
  maxChars: number;
  maxImages: number;
  concurrency: number;
}

export interface ModelChoice {
  id: string;
  name: string;
  description: string;
  efforts: string[];
}

export interface CachedCatalog {
  provider: Provider;
  scope: string;
  catalog: ModelCatalog;
  /** 取得日時（RFC 3339） */
  fetchedAt: string;
}

export interface ModelCatalog {
  models: ModelChoice[];
  defaultModel: string | null;
}

export interface ConnectionCheck {
  ok: boolean;
  message: string;
}

export type DateFallback = "modified" | "omit" | "unknown";

export interface NamingExample {
  content: string;
  filename: string;
}

export interface RulePreset {
  id: string;
  name: string;
  description: string;
  template: string;
  dateFormat: string;
  dateFallback: DateFallback;
  separator: string;
  maxLength: number;
  replaceSpaces: boolean;
  instructions: string;
  examples: NamingExample[];
}

export type FileKind =
  | "pdf"
  | "word"
  | "excel"
  | "powerPoint"
  | "text"
  | "dxf"
  | "dwg"
  | "image"
  | "unsupported";

export interface FileEntry {
  id: string;
  path: string;
  name: string;
  extension: string;
  kind: FileKind;
  size: number;
  modified: string | null;
  /** ファイルの実体（ボリューム番号とファイル番号）。リネーム時に同じファイルかを確かめる */
  fileKey?: string | null;
}

export interface MetaField {
  key: string;
  value: string;
}

export interface ExtractedContent {
  text: string;
  truncated: boolean;
  metadata: MetaField[];
  imageCount: number;
  notes: string[];
}

export interface Proposal {
  fileId: string;
  stem: string;
  newName: string;
  fileKey?: string | null;
  reason: string;
  confidence: number;
  model: string | null;
  effort: string | null;
}

export type FileProgress =
  | { status: "extracting"; fileId: string }
  | { status: "waiting"; fileId: string }
  | { status: "proposed"; fileId: string; proposal: Proposal; content: ExtractedContent; usage: TokenUsage | null }
  | { status: "failed"; fileId: string; message: string; usage: TokenUsage | null };

export interface RenameRequest {
  fileId: string;
  path: string;
  newName: string;
}

export interface RenameOutcome {
  fileId: string;
  from: string;
  to: string | null;
  error: string | null;
}

export interface RenamedPair {
  from: string;
  to: string;
  fileKey?: string | null;
  /** 元に戻すが途中で失敗して to を一時名に書き換えたとき、一覧に出ているリネーム後のパス。 */
  listed?: string | null;
}

export interface RenameBatch {
  id: string;
  executedAt: string;
  presetName: string;
  entries: RenamedPair[];
  undone: boolean;
}

export interface AppState {
  settings: ConnectionSettings;
  presets: RulePreset[];
  selectedPresetId: string;
  version: string;
  /** 本体が Business 版（Amazon Bedrock 専用）か */
  business: boolean;
}

export interface FinishedEvent {
  cancelled: boolean;
}
