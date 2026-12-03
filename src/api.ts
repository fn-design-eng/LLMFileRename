import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppState,
  ConnectionCheck,
  ConnectionSettings,
  FileEntry,
  FileProgress,
  FinishedEvent,
  CachedCatalog,
  ModelPrice,
  RenameBatch,
  RenameOutcome,
  RenameRequest,
  RulePreset,
} from "./types";

/** invoke の失敗を表示用の文字列にする。 */
export function errorMessage(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}

export const api = {
  getState: () => invoke<AppState>("get_state"),
  /** ヘルプを開く（topic はページ名。省略すると最初のページ） */
  openHelp: (topic?: string) => invoke<void>("open_help", { topic: topic ?? null }),
  /** 本アプリと第三者のソフトウェアのライセンス（exe に埋め込んだもの） */
  licenses: () => invoke<{ app: string; thirdParty: string }>("licenses"),
  saveSettings: (settings: ConnectionSettings) => invoke<void>("save_settings", { settings }),
  savePresets: (presets: RulePreset[], selectedPresetId: string) =>
    invoke<void>("save_presets", { presets, selectedPresetId }),
  importPresets: (path: string) => invoke<RulePreset[]>("import_presets", { path }),
  exportPresets: (path: string, presets: RulePreset[]) =>
    invoke<void>("export_presets", { path, presets }),
  checkConnection: (settings: ConnectionSettings) =>
    invoke<ConnectionCheck>("check_connection", { settings }),
  loadModels: (settings: ConnectionSettings) => invoke<CachedCatalog>("load_models", { settings }),
  cachedModels: (settings: ConnectionSettings) => invoke<CachedCatalog | null>("cached_models", { settings }),
  defaultPrices: (modelIds: string[]) => invoke<(ModelPrice | null)[]>("default_prices", { modelIds }),
  claudePriceModels: () => invoke<string[]>("claude_price_models"),
  addPaths: (paths: string[], recursive: boolean) =>
    invoke<FileEntry[]>("add_paths", { paths, recursive }),
  startProposals: (files: FileEntry[], reserved: RenameRequest[], preset: RulePreset, settings: ConnectionSettings) =>
    invoke<void>("start_proposals", { files, reserved, preset, settings }),
  cancelProposals: () => invoke<void>("cancel_proposals"),
  previewPrompt: (file: FileEntry | null, preset: RulePreset) =>
    invoke<string>("preview_prompt", { file, preset }),
  executeRenames: (requests: RenameRequest[], presetName: string) =>
    invoke<{ batch: RenameBatch | null; outcomes: RenameOutcome[]; historyError: string | null }>("execute_renames", {
      requests,
      presetName,
    }),
  listHistory: () => invoke<RenameBatch[]>("list_history"),
  undoBatch: (id: string) =>
    invoke<{ outcomes: RenameOutcome[]; historyError: string | null }>("undo_batch", { id }),
  openPath: (path: string, reveal: boolean) => invoke<void>("open_path", { path, reveal }),
};

export function onProgress(cb: (p: FileProgress) => void): Promise<UnlistenFn> {
  return listen<FileProgress>("rename://progress", (e) => cb(e.payload));
}

export function onFinished(cb: (p: FinishedEvent) => void): Promise<UnlistenFn> {
  return listen<FinishedEvent>("rename://finished", (e) => cb(e.payload));
}
