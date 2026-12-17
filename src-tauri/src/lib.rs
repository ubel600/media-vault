mod db;
mod duplicates;
mod media;
mod models;
mod protocol;
mod scanner;
mod scene_explorer;
mod stream_server;
mod suggest;
mod updater;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, Size, State, WebviewUrl, WebviewWindowBuilder,
};

use crate::db::Database;
use crate::duplicates::find_duplicate_groups;
use crate::media::{
    check_ffmpeg_available, generate_scene_thumbnail, generate_thumbnail, generate_thumbnail_at,
    generate_thumbnail_from_image, is_web_native_video, prepare_playable_mp4, probe_video,
};
use crate::models::{
    AppStats, CacheCleanupResult, CacheStats, DuplicateGroup, DuplicateSearchOptions, FolderItem,
    PlayVideoPayload, PlayerSizeConfig, SceneExplorerImportResult, SceneExplorerPaths, TagItem,
    TagSuggestion, UpdateCheckResult, UpdateConfig, VideoItem, VideoQuery,
};

pub struct AppState {
    pub db: Arc<Database>,
    pub thumb_dir: PathBuf,
    pub transcode_dir: PathBuf,
    pub stream_port: u16,
    pub scanning: Arc<AtomicBool>,
    pub cancel_scan: Arc<AtomicBool>,
    pub current_playback: Mutex<Option<PlayVideoPayload>>,
}

#[tauri::command]
fn get_stats(state: State<'_, AppState>) -> Result<AppStats, String> {
    let (total_videos, total_size, total_tags, phash_ready_count, thumb_ready_count) =
        state.db.get_stats()?;
    Ok(AppStats {
        total_videos,
        total_size,
        total_tags,
        phash_ready_count,
        thumb_ready_count,
        ffmpeg_available: check_ffmpeg_available(),
    })
}

#[tauri::command]
fn list_folders(state: State<'_, AppState>) -> Result<Vec<FolderItem>, String> {
    state.db.list_folders()
}

#[tauri::command]
fn add_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    auto_scan: bool,
) -> Result<FolderItem, String> {
    let folder = state.db.add_folder(&path)?;
    if auto_scan {
        let _ = start_scan_internal(app, &state, Some(vec![path.clone()]), Some(path));
    }
    Ok(folder)
}

#[tauri::command]
fn remove_folder(
    state: State<'_, AppState>,
    folder_id: i64,
    remove_videos: bool,
) -> Result<(), String> {
    state.db.remove_folder(folder_id, remove_videos)
}

fn start_scan_internal(
    app: AppHandle,
    state: &AppState,
    specific_folders: Option<Vec<String>>,
    priority_folder: Option<String>,
) -> Result<bool, String> {
    if state
        .scanning
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(false);
    }

    let mut folders = match specific_folders {
        Some(f) => f,
        None => state
            .db
            .list_folders()?
            .into_iter()
            .map(|f| f.path)
            .collect(),
    };

    // 表示中の優先フォルダがあれば走査順も先頭に移動
    if let Some(ref pf) = priority_folder {
        if let Some(pos) = folders.iter().position(|f| f == pf) {
            let item = folders.remove(pos);
            folders.insert(0, item);
        }
    }

    let db = state.db.clone();
    let thumb_dir = state.thumb_dir.clone();
    let flag = state.scanning.clone();
    let cancel = state.cancel_scan.clone();

    std::thread::spawn(move || {
        scanner::run_scan(app, db, thumb_dir, folders, priority_folder, flag, cancel);
    });

    Ok(true)
}

#[tauri::command]
fn scan_all_folders(
    app: AppHandle,
    state: State<'_, AppState>,
    priority_folder: Option<String>,
) -> Result<bool, String> {
    start_scan_internal(app, &state, None, priority_folder)
}

#[tauri::command]
fn start_duplicate_analysis(app: AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    if state
        .scanning
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(false);
    }

    let db = state.db.clone();
    let flag = state.scanning.clone();
    let cancel = state.cancel_scan.clone();

    std::thread::spawn(move || {
        scanner::run_duplicate_analysis(app, db, flag, cancel);
    });

    Ok(true)
}

#[tauri::command]
fn start_multi_thumb_generation(
    app: AppHandle,
    state: State<'_, AppState>,
    priority_folder: Option<String>,
) -> Result<bool, String> {
    if state
        .scanning
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(false);
    }

    let db = state.db.clone();
    let thumb_dir = state.thumb_dir.clone();
    let flag = state.scanning.clone();
    let cancel = state.cancel_scan.clone();

    std::thread::spawn(move || {
        scanner::run_multi_thumb_generation(app, db, thumb_dir, priority_folder, flag, cancel);
    });

    Ok(true)
}

#[tauri::command]
fn cancel_scan(state: State<'_, AppState>) -> bool {
    if state.scanning.load(Ordering::SeqCst) {
        state.cancel_scan.store(true, Ordering::SeqCst);
        true
    } else {
        false
    }
}

#[tauri::command]
fn is_scanning(state: State<'_, AppState>) -> bool {
    state.scanning.load(Ordering::SeqCst)
}

#[tauri::command]
fn query_videos(state: State<'_, AppState>, query: VideoQuery) -> Result<Vec<VideoItem>, String> {
    state.db.query_videos(&query)
}

#[tauri::command]
fn get_videos_by_ids(
    state: State<'_, AppState>,
    video_ids: Vec<i64>,
) -> Result<Vec<VideoItem>, String> {
    let mut out = Vec::with_capacity(video_ids.len());
    for id in video_ids {
        if let Some(v) = state.db.get_video_by_id(id)? {
            out.push(v);
        }
    }
    Ok(out)
}

#[tauri::command]
fn list_videos_missing_thumb_color(state: State<'_, AppState>) -> Result<Vec<i64>, String> {
    state.db.list_videos_missing_thumb_color()
}

#[tauri::command]
fn save_thumb_colors(
    state: State<'_, AppState>,
    items: Vec<(i64, f64)>,
) -> Result<(), String> {
    state.db.update_thumb_colors(&items)
}

#[tauri::command]
fn list_tags(state: State<'_, AppState>) -> Result<Vec<TagItem>, String> {
    state.db.list_tags()
}

#[tauri::command]
fn create_tag(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    color: String,
) -> Result<TagItem, String> {
    let tag = state.db.create_tag(&name, &color)?;
    let _ = app.emit("tags-updated", ());
    Ok(tag)
}

#[tauri::command]
fn update_tag(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    name: String,
    color: String,
) -> Result<(), String> {
    state.db.update_tag(id, &name, &color)?;
    let _ = app.emit("tags-updated", ());
    Ok(())
}

#[tauri::command]
fn delete_tag(app: AppHandle, state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.db.delete_tag(id)?;
    let _ = app.emit("tags-updated", ());
    Ok(())
}

#[tauri::command]
async fn suggest_tags_for_video(
    state: State<'_, AppState>,
    video_id: i64,
) -> Result<Vec<TagSuggestion>, String> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || suggest::suggest_tags_for_video(&db, video_id))
        .await
        .map_err(|e| format!("タグ提案エラー: {e}"))?
}

#[tauri::command]
fn assign_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    video_ids: Vec<i64>,
    tag_ids: Vec<i64>,
) -> Result<(), String> {
    state.db.assign_tags_to_videos(&video_ids, &tag_ids)?;
    let _ = app.emit("tags-updated", ());
    Ok(())
}

#[tauri::command]
fn remove_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    video_ids: Vec<i64>,
    tag_ids: Vec<i64>,
) -> Result<(), String> {
    state.db.remove_tags_from_videos(&video_ids, &tag_ids)?;
    let _ = app.emit("tags-updated", ());
    Ok(())
}

#[tauri::command]
async fn find_duplicates(
    state: State<'_, AppState>,
    options: Option<DuplicateSearchOptions>,
) -> Result<Vec<DuplicateGroup>, String> {
    let db = state.db.clone();
    let opts = options.unwrap_or(DuplicateSearchOptions {
        min_similarity: Some(80.0),
        use_frame_match: Some(true),
        use_color_hist: Some(true),
        use_sequence_match: Some(true),
    });
    tauri::async_runtime::spawn_blocking(move || {
        let items = db.get_all_videos_with_fingerprints()?;
        Ok(find_duplicate_groups(items, &opts))
    })
    .await
    .map_err(|e| format!("重複検出タスクエラー: {e}"))?
}

#[tauri::command]
async fn delete_videos(
    state: State<'_, AppState>,
    video_ids: Vec<i64>,
    use_trash: bool,
    transfer_tags_to: Option<i64>,
) -> Result<usize, String> {
    if video_ids.is_empty() {
        return Ok(0);
    }

    let db = state.db.clone();
    let thumb_dir = state.thumb_dir.clone();
    let transcode_dir = state.transcode_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        if let Some(target_id) = transfer_tags_to {
            let _ = db.transfer_tags(&video_ids, target_id);
        }

        let mut deleted_ids = Vec::new();
        let mut errors = Vec::new();

        for id in video_ids {
            if let Ok(Some(path_str)) = db.get_video_path(id) {
                let p = Path::new(&path_str);
                if p.exists() {
                    let res = if use_trash {
                        trash::delete(p).map_err(|e| format!("{path_str}: {e}"))
                    } else {
                        std::fs::remove_file(p).map_err(|e| format!("{path_str}: {e}"))
                    };
                    if let Err(err) = res {
                        errors.push(err);
                        continue;
                    }
                }
                let _ = std::fs::remove_file(thumb_dir.join(format!("{id}.jpg")));
                for slot in 0..5 {
                    let _ = std::fs::remove_file(thumb_dir.join(format!("m_{id}_{slot}.jpg")));
                }
                let _ = std::fs::remove_file(transcode_dir.join(format!("{id}.mp4")));
                deleted_ids.push(id);
            }
        }

        db.delete_videos_by_ids(&deleted_ids)?;

        if !errors.is_empty() && deleted_ids.is_empty() {
            return Err(errors.join("\n"));
        }

        Ok(deleted_ids.len())
    })
    .await
    .map_err(|e| format!("削除タスクエラー: {e}"))?
}

#[tauri::command]
fn get_player_size(state: State<'_, AppState>) -> PlayerSizeConfig {
    state.db.get_player_size()
}

#[tauri::command]
async fn set_player_size(
    app: AppHandle,
    state: State<'_, AppState>,
    config: PlayerSizeConfig,
) -> Result<(), String> {
    let clamped = PlayerSizeConfig {
        width: config.width.clamp(360, 2560),
        height: config.height.clamp(240, 1440),
        always_on_top: config.always_on_top,
    };
    state.db.save_player_size(&clamped)?;

    if let Some(win) = app.get_webview_window("player") {
        let _ = win.set_size(Size::Logical(LogicalSize {
            width: clamped.width as f64,
            height: clamped.height as f64,
        }));
        let _ = win.set_always_on_top(clamped.always_on_top);
    }

    let _ = app.emit("player-size-changed", &clamped);
    Ok(())
}

/// マウスドラッグでのリサイズ結果をDBに保存（ウィンドウの再リサイズは行わない）
#[tauri::command]
fn save_player_size_only(
    app: AppHandle,
    state: State<'_, AppState>,
    config: PlayerSizeConfig,
) -> Result<(), String> {
    let clamped = PlayerSizeConfig {
        width: config.width.clamp(360, 2560),
        height: config.height.clamp(240, 1440),
        always_on_top: config.always_on_top,
    };
    state.db.save_player_size(&clamped)?;
    let _ = app.emit("player-size-changed", &clamped);
    Ok(())
}

/// Windows WebView2 では同期コマンド内でのウィンドウ生成がデッドロックするため必ず async fn にする
#[tauri::command]
async fn open_player_window(
    app: AppHandle,
    state: State<'_, AppState>,
    video_id: i64,
    playlist_ids: Vec<i64>,
    start_seconds: Option<f64>,
) -> Result<PlayVideoPayload, String> {
    if let Ok(new_count) = state.db.increment_play_count(video_id) {
        let _ = app.emit("play-count-updated", (video_id, new_count));
    }

    let video = state
        .db
        .get_video_by_id(video_id)?
        .ok_or_else(|| "指定された動画が見つかりません".to_string())?;

    let native = is_web_native_video(&video.path);
    let port = state.stream_port;
    let playback_url = if native {
        format!("http://127.0.0.1:{port}/video/{}", video.id)
    } else {
        // 非対応形式 (.m2ts 等) はディスクキャッシュ不要のリアルタイム fMP4 ストリームで即再生
        format!("http://127.0.0.1:{port}/stream/{}", video.id)
    };

    let payload = PlayVideoPayload {
        video: video.clone(),
        playback_url: playback_url.clone(),
        needs_transcode: false,
        playlist_ids,
        start_seconds,
    };

    {
        let mut guard = state.current_playback.lock().map_err(|e| e.to_string())?;
        *guard = Some(payload.clone());
    }

    let size_cfg = state.db.get_player_size();
    let title = format!(
        "{} ({}×{}) — MediaVault Player",
        video.filename, video.width, video.height
    );

    if let Some(win) = app.get_webview_window("player") {
        let _ = win.set_title(&title);
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit_to("player", "player-play", &payload);
    } else {
        let win = WebviewWindowBuilder::new(&app, "player", WebviewUrl::App("player.html".into()))
            .title(&title)
            .inner_size(size_cfg.width as f64, size_cfg.height as f64)
            .min_inner_size(360.0, 240.0)
            .resizable(true)
            .maximizable(true)
            .always_on_top(size_cfg.always_on_top)
            .center()
            .build()
            .map_err(|e| format!("プレイヤーウィンドウ作成失敗: {e}"))?;
        let _ = win.set_focus();
    }

    Ok(payload)
}

#[tauri::command]
async fn get_inline_playback_url(
    app: AppHandle,
    state: State<'_, AppState>,
    video_id: i64,
) -> Result<String, String> {
    let db = state.db.clone();
    let port = state.stream_port;

    let (path_str, new_count) = tauri::async_runtime::spawn_blocking(move || {
        let p = db
            .get_video_path(video_id)?
            .ok_or_else(|| "動画が見つかりません".to_string())?;
        let cnt = db.increment_play_count(video_id).unwrap_or(0);
        Ok::<(String, i64), String>((p, cnt))
    })
    .await
    .map_err(|e| format!("再生URL取得エラー: {e}"))??;

    if new_count > 0 {
        let _ = app.emit("play-count-updated", (video_id, new_count));
    }

    if is_web_native_video(&path_str) {
        Ok(format!("http://127.0.0.1:{port}/video/{video_id}"))
    } else {
        // 非対応形式はディスク不要のリアルタイム fMP4 ストリームで即再生
        Ok(format!("http://127.0.0.1:{port}/stream/{video_id}"))
    }
}

#[tauri::command]
fn get_current_playback(state: State<'_, AppState>) -> Option<PlayVideoPayload> {
    state
        .current_playback
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
}

#[tauri::command]
async fn transcode_video_for_playback(
    state: State<'_, AppState>,
    video_id: i64,
) -> Result<String, String> {
    let path_str = state
        .db
        .get_video_path(video_id)?
        .ok_or_else(|| "動画が見つかりません".to_string())?;
    let transcode_dir = state.transcode_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        prepare_playable_mp4(video_id, Path::new(&path_str), &transcode_dir)
    })
    .await
    .map_err(|e| format!("変換タスクエラー: {e}"))??;

    let port = state.stream_port;
    Ok(format!("http://127.0.0.1:{port}/transcoded/{video_id}.mp4"))
}

#[tauri::command]
async fn set_thumbnail_from_time(
    app: AppHandle,
    state: State<'_, AppState>,
    video_id: i64,
    time_sec: f64,
) -> Result<(), String> {
    let db = state.db.clone();
    let thumb_dir = state.thumb_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path_str = db
            .get_video_path(video_id)?
            .ok_or_else(|| "動画が見つかりません".to_string())?;
        let thumb_path = thumb_dir.join(format!("{video_id}.jpg"));
        generate_thumbnail_at(Path::new(&path_str), &thumb_path, time_sec)?;
        db.mark_thumb_ready(video_id)?;
        if let Ok(Some(hs)) = db.get_video_content_hash(video_id) {
            let _ = std::fs::copy(&thumb_path, thumb_dir.join(format!("h_{hs}.jpg")));
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| format!("サムネイル生成エラー: {e}"))??;

    let _ = app.emit("thumbnail-updated", video_id);
    Ok(())
}

#[tauri::command]
async fn set_thumbnail_from_image(
    app: AppHandle,
    state: State<'_, AppState>,
    video_id: i64,
    image_path: String,
) -> Result<(), String> {
    let db = state.db.clone();
    let thumb_dir = state.thumb_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let thumb_path = thumb_dir.join(format!("{video_id}.jpg"));
        generate_thumbnail_from_image(Path::new(&image_path), &thumb_path)?;
        db.mark_thumb_ready(video_id)?;
        if let Ok(Some(hs)) = db.get_video_content_hash(video_id) {
            let _ = std::fs::copy(&thumb_path, thumb_dir.join(format!("h_{hs}.jpg")));
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| format!("サムネイル生成エラー: {e}"))??;

    let _ = app.emit("thumbnail-updated", video_id);
    Ok(())
}

#[tauri::command]
async fn refresh_video_thumbnails(
    app: AppHandle,
    state: State<'_, AppState>,
    video_ids: Vec<i64>,
) -> Result<usize, String> {
    if video_ids.is_empty() {
        return Ok(0);
    }

    let db = state.db.clone();
    let thumb_dir = state.thumb_dir.clone();
    let app_clone = app.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let mut updated = 0usize;
        for id in video_ids {
            let path_str = match db.get_video_path(id) {
                Ok(Some(p)) => p,
                _ => continue,
            };
            let p = Path::new(&path_str);
            if !p.exists() {
                continue;
            }

            // メタデータを再取得して正しい長さ・解像度を反映
            let probe = probe_video(p);

            // 1枚サムネイルを再生成
            let thumb_path = thumb_dir.join(format!("{id}.jpg"));
            let _ = std::fs::remove_file(&thumb_path);
            let ok = generate_thumbnail(p, &thumb_path, probe.duration_ms);
            let thumb_state = if ok {
                if let Ok(Some(hs)) = db.get_video_content_hash(id) {
                    let _ = std::fs::copy(&thumb_path, thumb_dir.join(format!("h_{hs}.jpg")));
                }
                1
            } else {
                2
            };

            // 5枚サムネイルも削除して最新ロジックで再生成
            for slot in 0..5u8 {
                let multi_path = thumb_dir.join(format!("m_{id}_{slot}.jpg"));
                let _ = std::fs::remove_file(&multi_path);
                let _ = generate_scene_thumbnail(p, &multi_path, probe.duration_ms, slot);
            }

            let _ = db.update_video_basic_analysis(
                id,
                probe.duration_ms,
                probe.width,
                probe.height,
                &probe.codec,
                probe.bitrate,
                thumb_state,
            );

            let _ = app_clone.emit("thumbnail-updated", id);
            updated += 1;
        }
        Ok(updated)
    })
    .await
    .map_err(|e| format!("サムネイル再生成エラー: {e}"))?
}

#[tauri::command]
fn reset_play_count(
    app: AppHandle,
    state: State<'_, AppState>,
    video_id: i64,
) -> Result<(), String> {
    state.db.reset_play_count(video_id)?;
    let _ = app.emit("play-count-updated", (video_id, 0_i64));
    Ok(())
}

#[tauri::command]
fn open_external_player(
    app: AppHandle,
    state: State<'_, AppState>,
    video_id: i64,
) -> Result<(), String> {
    let path_str = state
        .db
        .get_video_path(video_id)?
        .ok_or_else(|| "動画が見つかりません".to_string())?;

    if let Ok(new_count) = state.db.increment_play_count(video_id) {
        let _ = app.emit("play-count-updated", (video_id, new_count));
    }

    #[cfg(windows)]
    {
        Command::new("cmd")
            .args(["/C", "start", "", &path_str])
            .spawn()
            .map_err(|e| format!("外部プレイヤー起動失敗: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
fn get_app_version() -> String {
    updater::CURRENT_VERSION.to_string()
}

#[tauri::command]
fn get_update_config(state: State<'_, AppState>) -> UpdateConfig {
    state.db.get_update_config()
}

#[tauri::command]
fn save_update_config(state: State<'_, AppState>, config: UpdateConfig) -> Result<(), String> {
    state.db.save_update_config(&config)
}

#[tauri::command]
async fn check_for_updates(
    state: State<'_, AppState>,
    config_override: Option<UpdateConfig>,
) -> Result<UpdateCheckResult, String> {
    let cfg = config_override.unwrap_or_else(|| state.db.get_update_config());
    tauri::async_runtime::spawn_blocking(move || updater::check_github_release(&cfg))
        .await
        .map_err(|e| format!("アップデート確認タスクエラー: {e}"))?
}

#[tauri::command]
async fn apply_update_and_restart(
    app: AppHandle,
    state: State<'_, AppState>,
    download_url: String,
) -> Result<(), String> {
    let token = state.db.get_update_config().github_token;
    tauri::async_runtime::spawn_blocking(move || {
        updater::download_and_replace_exe(&download_url, token.as_deref())
    })
    .await
    .map_err(|e| format!("アップデート適用エラー: {e}"))??;

    // 新しい EXE が起動したので現在のプロセスを終了
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn detect_scene_explorer_paths() -> SceneExplorerPaths {
    scene_explorer::detect_default_paths()
}

#[tauri::command]
async fn import_from_scene_explorer(
    state: State<'_, AppState>,
    db_path: String,
    scexd_path: String,
    import_play_counts: bool,
) -> Result<SceneExplorerImportResult, String> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        scene_explorer::import_from_scene_explorer(&db, &db_path, &scexd_path, import_play_counts)
    })
    .await
    .map_err(|e| format!("インポートタスクエラー: {e}"))?
}

fn is_orphan_thumb_file(
    filename: &str,
    valid_ids: &std::collections::HashSet<i64>,
    valid_hashes: &std::collections::HashSet<String>,
) -> bool {
    let stem = match filename.strip_suffix(".jpg") {
        Some(s) => s,
        None => return true,
    };
    if let Some(hash) = stem.strip_prefix("h_") {
        !valid_hashes.contains(hash)
    } else if let Some(rest) = stem.strip_prefix("m_") {
        // m_<id>_<slot>.jpg
        match rest.split('_').next().and_then(|s| s.parse::<i64>().ok()) {
            Some(id) => !valid_ids.contains(&id),
            None => true,
        }
    } else if let Ok(id) = stem.parse::<i64>() {
        !valid_ids.contains(&id)
    } else {
        true
    }
}

#[tauri::command]
async fn inspect_cache(state: State<'_, AppState>) -> Result<CacheStats, String> {
    let db = state.db.clone();
    let thumb_dir = state.thumb_dir.clone();
    let transcode_dir = state.transcode_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let (valid_ids, valid_hashes) = db.get_valid_cache_keys()?;
        let mut stats = CacheStats {
            total_thumb_files: 0,
            total_thumb_bytes: 0,
            orphan_thumb_files: 0,
            orphan_thumb_bytes: 0,
            transcoded_files: 0,
            transcoded_bytes: 0,
        };

        if let Ok(entries) = std::fs::read_dir(&thumb_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                stats.total_thumb_files += 1;
                stats.total_thumb_bytes += size;

                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if is_orphan_thumb_file(name, &valid_ids, &valid_hashes) {
                    stats.orphan_thumb_files += 1;
                    stats.orphan_thumb_bytes += size;
                }
            }
        }

        if let Ok(entries) = std::fs::read_dir(&transcode_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                stats.transcoded_files += 1;
                stats.transcoded_bytes += size;
            }
        }

        Ok(stats)
    })
    .await
    .map_err(|e| format!("キャッシュ検査エラー: {e}"))?
}

#[tauri::command]
async fn cleanup_orphan_cache(
    state: State<'_, AppState>,
    include_transcoded: bool,
    include_multi_thumbs: Option<bool>,
) -> Result<CacheCleanupResult, String> {
    let db = state.db.clone();
    let thumb_dir = state.thumb_dir.clone();
    let transcode_dir = state.transcode_dir.clone();
    let clear_multi = include_multi_thumbs.unwrap_or(false);

    tauri::async_runtime::spawn_blocking(move || {
        let (valid_ids, valid_hashes) = db.get_valid_cache_keys()?;
        let mut deleted_files = 0usize;
        let mut freed_bytes = 0u64;

        if let Ok(entries) = std::fs::read_dir(&thumb_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let is_multi = name.starts_with("m_") && name.ends_with(".jpg");
                if (clear_multi && is_multi) || is_orphan_thumb_file(name, &valid_ids, &valid_hashes) {
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    if std::fs::remove_file(&path).is_ok() {
                        deleted_files += 1;
                        freed_bytes += size;
                    }
                }
            }
        }

        if include_transcoded {
            if let Ok(entries) = std::fs::read_dir(&transcode_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !path.is_file() {
                        continue;
                    }
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    if std::fs::remove_file(&path).is_ok() {
                        deleted_files += 1;
                        freed_bytes += size;
                    }
                }
            }
        }

        Ok(CacheCleanupResult {
            deleted_files,
            freed_bytes,
        })
    })
    .await
    .map_err(|e| format!("キャッシュ削除エラー: {e}"))?
}

#[tauri::command]
fn reveal_in_explorer(state: State<'_, AppState>, video_id: i64) -> Result<(), String> {
    let path_str = state
        .db
        .get_video_path(video_id)?
        .ok_or_else(|| "動画が見つかりません".to_string())?;

    #[cfg(windows)]
    {
        Command::new("explorer")
            .args(["/select,", &path_str])
            .spawn()
            .map_err(|e| format!("エクスプローラー起動失敗: {e}"))?;
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    updater::cleanup_old_binaries();

    let data_root = dirs_data_root();
    let db_path = data_root.join("mediavault.db");
    let thumb_dir = data_root.join("thumbs");
    let transcode_dir = data_root.join("transcoded");
    let _ = std::fs::create_dir_all(&thumb_dir);
    let _ = std::fs::create_dir_all(&transcode_dir);

    let db = Arc::new(Database::open(&db_path).expect("SQLite データベースの初期化に失敗しました"));
    let db_for_thumb = db.clone();
    let db_for_media = db.clone();
    let thumb_dir_for_proto = thumb_dir.clone();
    let transcode_dir_for_proto = transcode_dir.clone();
    let multi_thumb_limiter = Arc::new(protocol::MultiThumbLimiter::new(4));

    let stream_port = stream_server::start_stream_server(db.clone(), transcode_dir.clone());

    let state = AppState {
        db,
        thumb_dir,
        transcode_dir,
        stream_port,
        scanning: Arc::new(AtomicBool::new(false)),
        cancel_scan: Arc::new(AtomicBool::new(false)),
        current_playback: Mutex::new(None),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .register_asynchronous_uri_scheme_protocol("thumb", move |ctx, req, responder| {
            let app_c = ctx.app_handle().clone();
            let db_c = db_for_thumb.clone();
            let dir_c = thumb_dir_for_proto.clone();
            let lim_c = multi_thumb_limiter.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let resp = protocol::handle_thumb_protocol(&app_c, &db_c, &dir_c, &lim_c, req);
                responder.respond(resp);
            });
        })
        .register_uri_scheme_protocol("media", move |_ctx, req| {
            protocol::handle_media_protocol(&db_for_media, &transcode_dir_for_proto, req)
        })
        .invoke_handler(tauri::generate_handler![
            get_stats,
            list_folders,
            add_folder,
            remove_folder,
            scan_all_folders,
            start_duplicate_analysis,
            start_multi_thumb_generation,
            cancel_scan,
            is_scanning,
            query_videos,
            get_videos_by_ids,
            list_videos_missing_thumb_color,
            save_thumb_colors,
            list_tags,
            create_tag,
            update_tag,
            delete_tag,
            suggest_tags_for_video,
            assign_tags,
            remove_tags,
            find_duplicates,
            delete_videos,
            get_player_size,
            set_player_size,
            save_player_size_only,
            open_player_window,
            get_inline_playback_url,
            get_current_playback,
            transcode_video_for_playback,
            set_thumbnail_from_time,
            set_thumbnail_from_image,
            refresh_video_thumbnails,
            reset_play_count,
            get_app_version,
            get_update_config,
            save_update_config,
            check_for_updates,
            apply_update_and_restart,
            detect_scene_explorer_paths,
            import_from_scene_explorer,
            inspect_cache,
            cleanup_orphan_cache,
            open_external_player,
            reveal_in_explorer,
        ])
        .run(tauri::generate_context!())
        .expect("MediaVault の起動に失敗しました");
}

fn dirs_data_root() -> PathBuf {
    // EXE と同じフォルダの data/ を優先使用（ポータブル仕様）
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            let portable = exe_dir.join("data");
            if std::fs::create_dir_all(&portable).is_ok() {
                return portable;
            }
        }
    }
    // 書き込み不可な場所（Program Files 等）に配置された場合のみ LocalAppData へフォールバック
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local_app_data).join("MediaVault");
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("data")
}
