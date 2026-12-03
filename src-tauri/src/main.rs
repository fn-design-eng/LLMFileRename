#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod extract;
mod llm;
mod model;
mod names;
mod rename;
mod rules;
mod settings;

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use model::{
    ConnectionCheck, ConnectionSettings, ExtractedContent, FileEntry, FileKind, FileProgress,
    ModelCatalog, Proposal, RenameBatch, RenameOutcome, RenameRequest, RulePreset, TokenUsage,
};
use serde::Serialize;
use settings::{PresetFile, Store};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio_util::sync::CancellationToken;

/// 通常版のアプリの識別子（設定フォルダの名前）。Business 版の初回の取り込み元。
#[cfg(feature = "bedrock")]
const STANDARD_IDENTIFIER: &str = "local.llmfilerename.desktop";

const PROGRESS_EVENT: &str = "rename://progress";
const FINISHED_EVENT: &str = "rename://finished";

struct AppState {
    store: Store,
    /// 実行中の命名処理（中止用）。
    running: Mutex<Option<CancellationToken>>,
    /// exe と同じフォルダの pdfium.dll（無ければ None）。
    pdfium_dll: Option<PathBuf>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InitialState {
    settings: ConnectionSettings,
    presets: Vec<RulePreset>,
    selected_preset_id: String,
    version: String,
    /// Business 版（Amazon Bedrock 専用）か。画面のビルドの版と食い違っていないかの確認にも使う。
    business: bool,
}

/// バージョン情報の「ライセンス」で表示する文（どちらもビルド時に exe に埋め込む）。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Licenses {
    /// 本アプリのライセンス（LICENSE）
    app: &'static str,
    /// 第三者のソフトウェアのライセンス（この版に入るものだけ。build.rs が作る）
    third_party: &'static str,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Finished {
    cancelled: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExecuteResult {
    batch: Option<RenameBatch>,
    outcomes: Vec<RenameOutcome>,
    /// 履歴を保存できなかったときの説明。
    history_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UndoResult {
    outcomes: Vec<RenameOutcome>,
    /// 履歴を更新できなかったときの説明（ファイルは戻っているので、結果は画面に反映する）。
    history_error: Option<String>,
}

// ---------------------------------------------------------------------------
// 設定・プリセット
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_state(app: AppHandle, state: State<'_, AppState>) -> InitialState {
    let presets = state.store.load_presets();
    InitialState {
        settings: state.store.load_settings(),
        presets: presets.presets,
        selected_preset_id: presets.selected_preset_id,
        version: app.package_info().version.to_string(),
        business: llm::BUSINESS,
    }
}

#[tauri::command]
fn licenses() -> Licenses {
    Licenses {
        app: include_str!("../../LICENSE"),
        third_party: include_str!(concat!(env!("OUT_DIR"), "/THIRD_PARTY_LICENSES.txt")),
    }
}

/// ヘルプのウィンドウのラベル。
const HELP_WINDOW: &str = "help";

/// ヘルプを開く（開いていれば前に出して、そのページへ移る）。`topic` はページ名（英小文字・数字・-）。
#[tauri::command]
async fn open_help(app: AppHandle, topic: Option<String>) -> Result<(), String> {
    let topic = topic.filter(|t| !t.is_empty() && t.len() <= 40 && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
    if let Some(window) = app.get_webview_window(HELP_WINDOW) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return app.emit_to(HELP_WINDOW, "help://topic", topic).map_err(|e| e.to_string());
    }
    let mut url = String::from("index.html?window=help");
    if let Some(topic) = &topic {
        url.push_str("&topic=");
        url.push_str(topic);
    }
    let title = if llm::BUSINESS { "LLMFileRename Business ヘルプ" } else { "LLMFileRename ヘルプ" };
    tauri::WebviewWindowBuilder::new(&app, HELP_WINDOW, tauri::WebviewUrl::App(url.into()))
        .title(title)
        .inner_size(900.0, 640.0)
        .min_inner_size(600.0, 400.0)
        .decorations(false)
        .shadow(true)
        .build()
        .map(|_| ())
        .map_err(|e| format!("ヘルプを開けませんでした（{e}）"))
}

#[tauri::command]
fn save_settings(settings: ConnectionSettings, state: State<'_, AppState>) -> Result<(), String> {
    state.store.save_settings(&settings)
}

#[tauri::command]
fn save_presets(
    presets: Vec<RulePreset>,
    selected_preset_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.store.save_presets(&PresetFile { presets, selected_preset_id })
}

#[tauri::command]
fn import_presets(path: String) -> Result<Vec<RulePreset>, String> {
    settings::import_presets(Path::new(&path))
}

#[tauri::command]
fn export_presets(path: String, presets: Vec<RulePreset>) -> Result<(), String> {
    settings::export_presets(Path::new(&path), &presets)
}

// ---------------------------------------------------------------------------
// 接続
// ---------------------------------------------------------------------------

#[tauri::command]
async fn check_connection(settings: ConnectionSettings) -> ConnectionCheck {
    llm::check_connection(&settings).await
}

/// アダプターからモデル一覧を取り直し、接続先ごとに保存する。
#[tauri::command]
async fn load_models(settings: ConnectionSettings, state: State<'_, AppState>) -> Result<settings::CachedCatalog, String> {
    let catalog: ModelCatalog = llm::load_models(&settings).await?;
    state.store.save_catalog(&settings, &catalog)
}

/// モデル ID ごとの単価の初期値（100 万トークンあたりのドル）。
#[tauri::command]
fn default_prices(model_ids: Vec<String>) -> Vec<Option<model::ModelPrice>> {
    llm::default_prices(&model_ids)
}

/// 単価表に Claude サブスクの行として並べるモデル。
#[tauri::command]
fn claude_price_models() -> Vec<String> {
    llm::claude_price_models()
}

/// 前回取得したモデル一覧（無ければ null）。
#[tauri::command]
fn cached_models(settings: ConnectionSettings, state: State<'_, AppState>) -> Option<settings::CachedCatalog> {
    let mut cached = state.store.cached_catalog(&settings)?;
    llm::refresh_cached_catalog(settings.provider, &mut cached.catalog);
    Some(cached)
}

// ---------------------------------------------------------------------------
// ファイル
// ---------------------------------------------------------------------------

#[tauri::command]
async fn add_paths(paths: Vec<String>, recursive: bool) -> Result<Vec<FileEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut entries = Vec::new();
        for path in paths {
            collect(Path::new(&path), recursive, true, &mut entries);
        }
        entries
    })
    .await
    .map_err(|e| e.to_string())
}

fn collect(path: &Path, recursive: bool, top: bool, out: &mut Vec<FileEntry>) {
    let Ok(meta) = std::fs::metadata(path) else { return };
    if meta.is_dir() {
        if !top && !recursive {
            return;
        }
        let Ok(read) = std::fs::read_dir(path) else { return };
        let mut children: Vec<_> = read.flatten().map(|e| e.path()).collect();
        children.sort();
        for child in children {
            collect(&child, recursive, false, out);
        }
        return;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // 処理中の一時ファイルや Office のロックファイルは除く。
    if name.starts_with(".llmfr-") || name.starts_with("~$") {
        return;
    }
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let modified = meta
        .modified()
        .ok()
        .map(|t| chrono::DateTime::<chrono::Local>::from(t).to_rfc3339());
    out.push(FileEntry {
        id: uuid::Uuid::new_v4().to_string(),
        path: std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().into_owned(),
        kind: extract::classify(&extension),
        name,
        extension,
        size: meta.len(),
        modified,
        file_key: rename::file_key(path),
    });
}

// ---------------------------------------------------------------------------
// 命名案の作成
// ---------------------------------------------------------------------------

fn extract_options(settings: &ConnectionSettings, state: &AppState) -> extract::ExtractOptions {
    extract::ExtractOptions {
        max_chars: settings.max_chars.max(200),
        max_images: settings.max_images,
        pdfium_dll: state.pdfium_dll.clone(),
    }
}

async fn extract_file(file: &FileEntry, options: extract::ExtractOptions) -> Result<ExtractedContent, String> {
    if file.kind == FileKind::Unsupported {
        return Err("この形式の中身は読み取れません（対応形式: PDF・Word・Excel・PowerPoint・テキスト・DXF・DWG・画像）。".into());
    }
    let path = PathBuf::from(&file.path);
    let kind = file.kind;
    // 一覧に追加したときと同じファイルかを、読む前と読んだ後に確かめる（途中で置き換わった中身で命名しない）。
    let same_file = |path: &Path| -> Result<(), String> {
        if !cfg!(windows) {
            return Ok(());
        }
        match (&file.file_key, rename::file_key(path)) {
            (Some(expected), Some(now)) if *expected == now => Ok(()),
            (None, _) => Err("ファイルの実体を確かめられないため、読み取りません。一覧に追加し直してください。".into()),
            _ => Err("一覧に追加した後で、ファイルが移動したか別のファイルに置き換わっています。一覧に追加し直してください。".into()),
        }
    };
    same_file(&path)?;
    let content = {
        let path = path.clone();
        tauri::async_runtime::spawn_blocking(move || extract::extract(&path, kind, &options))
            .await
            .map_err(|e| e.to_string())??
    };
    same_file(&path)?;
    if content.text.trim().is_empty() && content.images.is_empty() && content.metadata.is_empty() {
        let mut message = "中身から文字を読み取れませんでした。".to_owned();
        for note in &content.notes {
            message.push(' ');
            message.push_str(note);
        }
        return Err(message);
    }
    Ok(content)
}

#[tauri::command]
fn start_proposals(
    files: Vec<FileEntry>,
    // 今回は作り直さない行の命名案（同じフォルダで重ならないよう使用済みにする）
    reserved: Vec<RenameRequest>,
    preset: RulePreset,
    settings: ConnectionSettings,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let cancel = {
        let mut running = state.running.lock().unwrap();
        if running.is_some() {
            return Err("命名案の作成を実行中です。".into());
        }
        let token = CancellationToken::new();
        *running = Some(token.clone());
        token
    };
    let options = extract_options(&settings, &state);
    tauri::async_runtime::spawn(async move {
        run_proposals(app.clone(), files, reserved, preset, settings, options, cancel.clone()).await;
        let state = app.state::<AppState>();
        *state.running.lock().unwrap() = None;
        let _ = app.emit(FINISHED_EVENT, Finished { cancelled: cancel.is_cancelled() });
    });
    Ok(())
}

#[tauri::command]
fn cancel_proposals(state: State<'_, AppState>) {
    if let Some(token) = state.running.lock().unwrap().as_ref() {
        token.cancel();
    }
}

fn emit(app: &AppHandle, progress: FileProgress) {
    if let FileProgress::Failed { file_id, message, .. } = &progress {
        // LLM の返答（ファイルの中身を含みうる）はログに残さない
        let message = message.split(llm::REPLY_MARK).next().unwrap_or_default();
        log_line(&format!("失敗 {file_id}: {message}"));
    }
    let _ = app.emit(PROGRESS_EVENT, progress);
}

/// 設定フォルダの llmfr.log に 1 行追記する（不具合の調査用。1 MB を超えたら作り直す）。
static LOG_PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn log_line(text: &str) {
    use std::io::Write;
    let Some(path) = LOG_PATH.get() else { return };
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = std::fs::remove_file(path);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{} {text}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

async fn run_proposals(
    app: AppHandle,
    files: Vec<FileEntry>,
    reserved: Vec<RenameRequest>,
    preset: RulePreset,
    settings: ConnectionSettings,
    options: extract::ExtractOptions,
    cancel: CancellationToken,
) {
    let check = llm::check_connection(&settings).await;
    if !check.ok {
        for file in &files {
            emit(&app, FileProgress::Failed { file_id: file.id.clone(), message: check.message.clone(), usage: None });
        }
        return;
    }
    let workers = settings.concurrency.clamp(1, 8).min(files.len().max(1));
    let registry = {
        let files = files.clone();
        tauri::async_runtime::spawn_blocking(move || names::NameRegistry::new(&files, &reserved))
            .await
            .unwrap_or_default()
    };
    let registry = Arc::new(Mutex::new(registry));
    let queue = Arc::new(Mutex::new(VecDeque::from(files)));
    let options = Arc::new(options);
    let preset = Arc::new(preset);
    let settings = Arc::new(settings);
    let mut handles = Vec::new();
    for _ in 0..workers {
        let (app, queue, registry, options, preset, settings, cancel) = (
            app.clone(),
            queue.clone(),
            registry.clone(),
            options.clone(),
            preset.clone(),
            settings.clone(),
            cancel.clone(),
        );
        handles.push(tauri::async_runtime::spawn(async move {
            worker(app, queue, registry, &options, &preset, &settings, cancel).await;
        }));
    }
    for handle in handles {
        let _ = handle.await;
    }
}

async fn worker(
    app: AppHandle,
    queue: Arc<Mutex<VecDeque<FileEntry>>>,
    registry: Arc<Mutex<names::NameRegistry>>,
    options: &extract::ExtractOptions,
    preset: &RulePreset,
    settings: &ConnectionSettings,
    cancel: CancellationToken,
) {
    let mut agent: Option<llm::Agent> = None;
    loop {
        let Some(file) = queue.lock().unwrap().pop_front() else { break };
        if cancel.is_cancelled() {
            emit(&app, FileProgress::Failed { file_id: file.id.clone(), message: "中止しました。".into(), usage: None });
            continue;
        }
        emit(&app, FileProgress::Extracting { file_id: file.id.clone() });
        let options_ref = options;
        let options = extract::ExtractOptions {
            max_chars: options.max_chars,
            max_images: options.max_images,
            pdfium_dll: options.pdfium_dll.clone(),
        };
        let content = match extract_file(&file, options).await {
            Ok(content) => content,
            Err(message) => {
                emit(&app, FileProgress::Failed { file_id: file.id.clone(), message, usage: None });
                continue;
            }
        };
        // 取り出しの間に中止された場合は、LLM を起動しない。
        if cancel.is_cancelled() {
            emit(&app, FileProgress::Failed { file_id: file.id.clone(), message: "中止しました。".into(), usage: None });
            continue;
        }
        // 画像を見るツールの元。聞き直しでも同じものを使い、呼び出し回数をファイル単位で数える。
        let visual = extract::visual_source(&file, options_ref).map(Arc::new);
        emit(&app, FileProgress::Waiting { file_id: file.id.clone() });
        if agent.is_none() {
            let started = tokio::select! {
                biased;
                _ = cancel.cancelled() => Err("中止しました。".to_owned()),
                started = llm::Agent::start(settings) => started,
            };
            match started {
                Ok(started) => agent = Some(started),
                Err(message) => {
                    fail_rest_if_setting_error(&app, &queue, &message);
                    emit(&app, FileProgress::Failed { file_id: file.id.clone(), message, usage: None });
                    continue;
                }
            }
        }
        let names = registry.lock().unwrap().folder_names(&file);
        let first = ask_stem(agent.as_mut().expect("起動済み"), preset, &file, &content, &names, visual.clone(), &cancel).await;
        // トークン使用量（Bedrock だけ）。聞き直しの分も足して、このファイルの分として画面に送る。
        let mut usage = TokenUsage::merge(None, agent.as_mut().and_then(llm::Agent::take_usage));
        let (raw, stem) = match first {
            Ok(pair) => pair,
            Err(message) => {
                fail_rest_if_setting_error(&app, &queue, &message);
                emit(&app, FileProgress::Failed { file_id: file.id.clone(), message, usage });
                // タイムアウトや中止の後は状態が不確かなので、次のファイルでは起動し直す。
                if let Some(old) = agent.take() {
                    old.shutdown().await;
                }
                continue;
            }
        };
        let mut chosen = (raw, stem);
        let claimed = registry.lock().unwrap().claim(&file, &rules::with_extension(&chosen.1, &file.extension));
        if !claimed {
            // 同じフォルダのほかのファイルと重なった。使用済みと伝えて 1 回だけ聞き直す。
            let mut names = registry.lock().unwrap().folder_names(&file);
            names.rejected = Some(chosen.1.clone());
            let retry = ask_stem(agent.as_mut().expect("起動済み"), preset, &file, &content, &names, visual.clone(), &cancel).await;
            usage = TokenUsage::merge(usage, agent.as_mut().and_then(llm::Agent::take_usage));
            let mut resolved = false;
            match retry {
                Ok((raw2, stem2)) => {
                    if registry.lock().unwrap().claim(&file, &rules::with_extension(&stem2, &file.extension)) {
                        chosen = (raw2, stem2);
                        chosen.0.reason = format!("{}（同じフォルダに同じ名前があったため、聞き直した命名案です）", chosen.0.reason);
                        resolved = true;
                    } else {
                        chosen = (raw2, stem2);
                    }
                }
                Err(_) => {
                    if let Some(old) = agent.take() {
                        old.shutdown().await;
                    }
                }
            }
            // 聞き直しの間に中止された場合は、連番の命名案を作らずに中止で終える。
            if !resolved && cancel.is_cancelled() {
                emit(&app, FileProgress::Failed { file_id: file.id.clone(), message: "中止しました。".into(), usage });
                continue;
            }
            if !resolved {
                // なお重なるので連番を付ける（聞き直しに失敗した場合は最初の命名案を使う）。
                let Some(numbered) = registry.lock().unwrap().claim_numbered(&file, &chosen.1, preset) else {
                    emit(&app, FileProgress::Failed {
                        file_id: file.id.clone(),
                        message: "同じフォルダに同じ名前があり、最大文字数の中で連番を付けられません。ルールの最大文字数を増やすか、名前を手で付けてください。".into(),
                        usage,
                    });
                    continue;
                };
                chosen.0.reason = format!("{}（同じフォルダに同じ名前があるため、連番を付けました）", chosen.0.reason);
                chosen.1 = numbered;
            }
        }
        let (raw, stem) = chosen;
        let proposal = Proposal {
            file_id: file.id.clone(),
            new_name: rules::with_extension(&stem, &file.extension),
            stem,
            reason: raw.reason,
            confidence: raw.confidence.clamp(0.0, 1.0),
            model: raw.model.or_else(|| settings.model.clone()),
            effort: raw.effort.or_else(|| settings.effort.clone()),
        };
        emit(&app, FileProgress::Proposed { file_id: file.id.clone(), proposal, content, usage });
    }
    if let Some(agent) = agent {
        agent.shutdown().await;
    }
}

/// LLM に命名案を 1 つ作らせ、ファイル名として使える形（拡張子なし）に整える。
async fn ask_stem(
    agent: &mut llm::Agent,
    preset: &RulePreset,
    file: &FileEntry,
    content: &ExtractedContent,
    names: &names::FolderNames,
    visual: Option<Arc<extract::VisualSource>>,
    cancel: &CancellationToken,
) -> Result<(llm::RawProposal, String), String> {
    let input = llm::ProposalInput {
        prompt: rules::build_prompt_with_names(preset, file, content, Some(names), views_of(visual.as_deref())),
        images: content.images.clone(),
        // 画像ファイル・PDF なら、LLM がページや一部を画像で見られるようにする
        visual,
        label: file.id.clone(),
    };
    let raw = agent.propose(input, cancel).await?;
    match rules::sanitize_stem(&raw.name, preset, &file.extension) {
        Some(stem) => Ok((raw, stem)),
        None => Err(format!("LLM の命名案「{}」にファイル名として使える文字がありません。", raw.name)),
    }
}

fn views_of(visual: Option<&extract::VisualSource>) -> Option<rules::Views> {
    visual.map(|v| if v.is_pdf() { rules::Views::Pdf } else { rules::Views::Image })
}

/// 選んだモデル・推論強度が使えなくなっている場合は、どのファイルでも同じ結果になるので、
/// 残りのファイルを同じ理由で失敗にして処理を止める。
fn is_setting_error(message: &str) -> bool {
    message.starts_with("選択中のモデル") || message.starts_with("選択中の推論強度")
}

fn fail_rest_if_setting_error(app: &AppHandle, queue: &Mutex<VecDeque<FileEntry>>, message: &str) {
    if !is_setting_error(message) {
        return;
    }
    let rest: Vec<FileEntry> = queue.lock().unwrap().drain(..).collect();
    for file in rest {
        emit(app, FileProgress::Failed { file_id: file.id, message: message.to_owned(), usage: None });
    }
}

#[tauri::command]
async fn preview_prompt(
    file: Option<FileEntry>,
    preset: RulePreset,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let settings = state.store.load_settings();
    match file {
        Some(file) => {
            let content = extract_file(&file, extract_options(&settings, &state)).await?;
            let views = views_of(extract::visual_source(&file, &extract_options(&settings, &state)).as_ref());
            let names = {
                let file = file.clone();
                tauri::async_runtime::spawn_blocking(move || names::NameRegistry::new(std::slice::from_ref(&file), &[]).folder_names(&file))
                    .await
                    .map_err(|e| e.to_string())?
            };
            Ok(rules::build_prompt_with_names(&preset, &file, &content, Some(&names), views))
        }
        None => {
            let sample = FileEntry {
                id: String::new(),
                path: r"D:\x\sample.pdf".into(),
                name: "sample.pdf".into(),
                extension: "pdf".into(),
                kind: FileKind::Pdf,
                size: 0,
                modified: Some(chrono::Local::now().to_rfc3339()),
                file_key: None,
            };
            let content = ExtractedContent {
                text: "（ここにファイルから取り出した本文が入ります）".into(),
                ..Default::default()
            };
            Ok(rules::build_prompt(&preset, &sample, &content))
        }
    }
}

// ---------------------------------------------------------------------------
// リネームと履歴
// ---------------------------------------------------------------------------

#[tauri::command]
async fn execute_renames(
    requests: Vec<RenameRequest>,
    preset_name: String,
    state: State<'_, AppState>,
) -> Result<ExecuteResult, String> {
    let history = state.store.history_path();
    let (batch, outcomes) =
        tauri::async_runtime::spawn_blocking(move || rename::execute(&requests, &preset_name))
            .await
            .map_err(|e| e.to_string())?;
    // 名前はもう変わっているので、履歴を保存できなくても結果は返す（画面に反映し、警告を出す）。
    let history_error = batch.as_ref().and_then(|batch| {
        rename::push_history(&history, batch.clone()).err().map(|e| {
            log_line(&format!("履歴の保存に失敗: {e}"));
            format!("リネームは実行しましたが、履歴を保存できませんでした（この実行は履歴から元に戻せません）。\n{e}")
        })
    });
    Ok(ExecuteResult { batch, outcomes, history_error })
}

#[tauri::command]
fn list_history(state: State<'_, AppState>) -> Vec<RenameBatch> {
    rename::load_history(&state.store.history_path())
}

#[tauri::command]
async fn undo_batch(id: String, state: State<'_, AppState>) -> Result<UndoResult, String> {
    let path = state.store.history_path();
    let batch = rename::load_history(&path)
        .into_iter()
        .find(|b| b.id == id)
        .ok_or("履歴が見つかりません。")?;
    if batch.undone {
        return Err("この処理は既に元に戻しています。".into());
    }
    let report = tauri::async_runtime::spawn_blocking(move || rename::undo(&batch))
        .await
        .map_err(|e| e.to_string())?;
    // 戻せたものだけ履歴から外す（戻せなかったものは、原因を解消してから再び戻せる）。
    let mut history_error = None;
    if !report.restored.is_empty() || !report.moved.is_empty() {
        // ファイルはもう戻っているので、履歴を更新できなくても結果は返す（画面に反映し、警告を出す）。
        if let Err(e) = rename::record_undo(&path, &id, &report.restored, &report.moved) {
            log_line(&format!("履歴の更新に失敗: {e}"));
            history_error = Some(format!(
                "元に戻しましたが、履歴を更新できませんでした（履歴には戻す前の状態が残っています）。\n{e}"
            ));
        }
    }
    Ok(UndoResult { outcomes: report.outcomes, history_error })
}

/// このアプリから既定のアプリで開いてよいファイルか（確認用に開く機能なので、中身を読める形式だけにする）。
/// プログラム・スクリプト・ショートカットなど、開くと実行される種類のファイルは開かない（「フォルダを開く」は使える）。
fn openable(path: &Path) -> bool {
    let extension = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    extract::classify(&extension) != FileKind::Unsupported
}

/// 一覧のファイルを既定のアプリで開く（`reveal` なら、エクスプローラーでそのファイルを選んだ状態で開く）。
#[tauri::command]
fn open_path(path: String, reveal: bool, app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let file = std::path::Path::new(&path);
    if !file.is_file() {
        return Err(format!("ファイルが見つかりません。
{path}"));
    }
    if !reveal && !openable(file) {
        return Err(format!(
            "このアプリから開けるのは、中身を読み取れる形式（PDF・Word・Excel・PowerPoint・テキスト・DXF・DWG・画像）だけです。必要なら「フォルダを開く」で場所を開いてください。
{path}"
        ));
    }
    let result = if reveal {
        app.opener().reveal_item_in_dir(file)
    } else {
        app.opener().open_path(path.as_str(), None::<&str>)
    };
    result.map_err(|e| format!("開けませんでした。
{path}
{e}"))
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let pdfium_dll = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|d| d.join("pdfium.dll")))
                .filter(|p| p.is_file());
            let _ = std::fs::create_dir_all(&dir);
            let _ = LOG_PATH.set(dir.join("llmfr.log"));
            let edition = if llm::BUSINESS { "Business 版" } else { "通常版" };
            log_line(&format!("起動 v{}（{edition}）", app.package_info().version));
            let store = Store::new(dir.clone());
            #[cfg(feature = "bedrock")]
            {
                // 開発版を Bedrock で使っていた人の設定を、通常版の設定フォルダから 1 回だけ取り込む。
                if let Some(old) = dir.parent().map(|p| p.join(STANDARD_IDENTIFIER)).filter(|old| old != &dir) {
                    match store.import_from_standard(&old) {
                        Ok(files) if !files.is_empty() => log_line(&format!("通常版の設定を取り込みました（{}）", files.join("、"))),
                        Ok(_) => {}
                        Err(error) => log_line(&format!("通常版の設定を取り込めませんでした: {error}")),
                    }
                }
            }
            app.manage(AppState { store, running: Mutex::new(None), pdfium_dll });
            Ok(())
        })
        // 本体のウィンドウを閉じたら、ヘルプのウィンドウが開いていてもアプリを終える。
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            licenses,
            open_help,
            save_settings,
            save_presets,
            import_presets,
            export_presets,
            check_connection,
            load_models,
            cached_models,
            default_prices,
            claude_price_models,
            add_paths,
            start_proposals,
            cancel_proposals,
            preview_prompt,
            execute_renames,
            list_history,
            undo_batch,
            open_path,
        ])
        .run(tauri::generate_context!())
        .expect("LLMFileRename を起動できませんでした");
}

#[cfg(test)]
mod pipeline_tests {
    use super::*;

    #[test]
    fn only_readable_formats_are_opened() {
        assert!(!openable(Path::new(r"D:\x\setup.EXE")));
        assert!(!openable(Path::new(r"D:\x\a.lnk")));
        assert!(!openable(Path::new(r"D:\x\run.ps1")));
        assert!(!openable(Path::new(r"D:\x\a.hta")));
        assert!(!openable(Path::new(r"D:\x\noext")));
        assert!(openable(Path::new(r"D:\x\a.PDF")));
        assert!(openable(Path::new(r"D:\x\a.docx")));
    }

    /// 実ファイルで「取り出し → 指示文 → LLM」を通す確認用。
    /// LLMFR_DEBUG_FILE にファイルのパス、LLMFR_PDFIUM_DLL に pdfium.dll を設定して実行する。
    #[tokio::test]
    #[ignore = "実ファイルと実機（Claude サブスク）が必要"]
    async fn live_pipeline_on_debug_file() {
        let Ok(path) = std::env::var("LLMFR_DEBUG_FILE") else { return };
        let mut entries = Vec::new();
        collect(Path::new(&path), false, true, &mut entries);
        let file = entries.pop().expect("ファイルがありません");
        // LLMFR_DEBUG_PROVIDER=chatgpt で ChatGPT サブスク（Codex）を使う（既定は Claude サブスク）。
        let settings = if std::env::var("LLMFR_DEBUG_PROVIDER").is_ok_and(|v| v == "chatgpt") {
            ConnectionSettings {
                provider: model::Provider::ChatGptSubscription,
                model: Some("gpt-6-luna".into()),
                effort: Some("medium".into()),
                ..ConnectionSettings::default()
            }
        } else {
            ConnectionSettings {
                model: Some("sonnet".into()),
                effort: Some("medium".into()),
                ..ConnectionSettings::default()
            }
        };
        let options = extract::ExtractOptions { max_chars: settings.max_chars, max_images: settings.max_images, pdfium_dll: None };
        let content = extract_file(&file, options).await;
        let content = match content {
            Ok(c) => c,
            Err(e) => panic!("EXTRACT ERROR: {e}"),
        };
        println!("EXTRACT ok: chars={} images={} notes={:?}", content.text.chars().count(), content.images.len(), content.notes);
        for m in content.metadata.iter().take(30) {
            println!("META {} = {}", m.key, m.value);
        }
        let index: usize = std::env::var("LLMFR_DEBUG_PRESET").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let preset = rules::builtin_presets().remove(index);
        let mut agent = llm::Agent::start(&settings).await.expect("start");
        let visual_options = extract::ExtractOptions { max_chars: 0, max_images: settings.max_images, pdfium_dll: None };
        let visual = extract::visual_source(&file, &visual_options).map(Arc::new);
        let mut prompt = rules::build_prompt_with_names(&preset, &file, &content, None, views_of(visual.as_deref()));
        // 確認用: LLMFR_DEBUG_APPEND の文を指示文の最後に足す（ツールの動作確認など）。
        if let Ok(extra) = std::env::var("LLMFR_DEBUG_APPEND") {
            prompt.push_str(&format!("
{extra}
"));
        }
        let input = llm::ProposalInput { prompt, images: content.images.clone(), visual, label: String::new() };
        let result = agent.propose(input, &CancellationToken::new()).await;
        agent.shutdown().await;
        match result {
            Ok(raw) => println!("PROPOSE ok: {} ({})", raw.name, raw.reason),
            Err(e) => panic!("PROPOSE ERROR: {e}"),
        }
    }
}
