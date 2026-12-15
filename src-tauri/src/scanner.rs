use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use rayon::prelude::*;
use tauri::{AppHandle, Emitter};
use walkdir::WalkDir;

use crate::db::Database;
use crate::media::{compute_video_fingerprints, generate_thumbnail, is_video_file, probe_video};
use crate::models::ScanProgress;

#[derive(Debug)]
struct AnalysisTask {
    id: i64,
    path: PathBuf,
    need_thumb: bool,
    need_phash: bool,
}

fn emit_progress(app: &AppHandle, phase: &str, current: usize, total: usize, message: String, done: bool) {
    let _ = app.emit(
        "scan-progress",
        ScanProgress {
            phase: phase.to_string(),
            current,
            total,
            message,
            done,
        },
    );
}

/// 指定フォルダ群を高速差分スキャンし、並列でメタデータ・サムネイル・映像指紋(dHash)を生成
pub fn run_scan(
    app: AppHandle,
    db: Arc<Database>,
    thumb_dir: PathBuf,
    folders: Vec<String>,
    scanning_flag: Arc<AtomicBool>,
) {
    let _guard = ResetFlagOnDrop(scanning_flag);

    if folders.is_empty() {
        emit_progress(&app, "done", 0, 0, "スキャン対象のフォルダがありません".into(), true);
        return;
    }

    emit_progress(&app, "discover", 0, 0, "動画ファイルを検索中...".into(), false);

    let mut tasks: Vec<AnalysisTask> = Vec::new();
    let mut total_discovered = 0usize;

    for folder in &folders {
        let root = Path::new(folder);
        if !root.exists() {
            continue;
        }

        let existing = db.get_existing_files_map(folder).unwrap_or_default();
        let mut seen_paths: HashSet<String> = HashSet::new();

        for entry in WalkDir::new(root).follow_links(false).into_iter().filter_map(Result::ok) {
            let path = entry.path();
            if !path.is_file() || !is_video_file(path) {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            let size = meta.len() as i64;
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            let path_str = path.to_string_lossy().to_string();
            let filename = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unknown")
                .to_string();

            seen_paths.insert(path_str.clone());
            total_discovered += 1;

            if let Some(&(id, old_size, old_mtime, thumb_ready, phash_status)) = existing.get(&path_str) {
                let thumb_exists = thumb_dir.join(format!("{id}.jpg")).exists();
                let unchanged = old_size == size && old_mtime == mtime;
                // phash_status == 3 が最新の16点指紋＋色彩ヒストグラム完了状態
                if unchanged && thumb_ready && thumb_exists && phash_status == 3 {
                    continue;
                }
                let id_final = if unchanged {
                    id
                } else {
                    match db.upsert_video_basic(&path_str, &filename, folder, size, mtime) {
                        Ok(v) => v,
                        Err(_) => continue,
                    }
                };
                tasks.push(AnalysisTask {
                    id: id_final,
                    path: path.to_path_buf(),
                    need_thumb: !(unchanged && thumb_ready && thumb_exists),
                    need_phash: !(unchanged && phash_status == 3),
                });
            } else if let Ok(id) = db.upsert_video_basic(&path_str, &filename, folder, size, mtime) {
                tasks.push(AnalysisTask {
                    id,
                    path: path.to_path_buf(),
                    need_thumb: true,
                    need_phash: true,
                });
            }
        }

        // ディスクから削除されたファイルをDBからも掃除
        let removed_ids: Vec<i64> = existing
            .iter()
            .filter(|(p, _)| !seen_paths.contains(*p))
            .map(|(_, &(id, _, _, _, _))| id)
            .collect();
        if !removed_ids.is_empty() {
            let _ = db.delete_videos_by_ids(&removed_ids);
            for id in removed_ids {
                let _ = std::fs::remove_file(thumb_dir.join(format!("{id}.jpg")));
            }
        }
    }

    let total_tasks = tasks.len();
    if total_tasks == 0 {
        emit_progress(
            &app,
            "done",
            total_discovered,
            total_discovered,
            format!("スキャン完了（{total_discovered}件、変更なし）"),
            true,
        );
        return;
    }

    emit_progress(
        &app,
        "analyze",
        0,
        total_tasks,
        format!("解析・サムネイル・重複指紋を並列生成中 (0 / {total_tasks})"),
        false,
    );

    // 適度な並列度（最大6スレッド）で FFmpeg / FFprobe を並列実行して最速化
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 6))
        .unwrap_or(4);

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build();

    let completed = Arc::new(AtomicUsize::new(0));

    let run_parallel = || {
        tasks.par_iter().for_each(|task| {
            let probe = probe_video(&task.path);
            let thumb_path = thumb_dir.join(format!("{}.jpg", task.id));

            let thumb_ok = if task.need_thumb {
                generate_thumbnail(&task.path, &thumb_path, probe.duration_ms)
            } else {
                thumb_path.exists()
            };

            let (phash_opt, hist_opt, phash_status) = if task.need_phash {
                match compute_video_fingerprints(&task.path, probe.duration_ms) {
                    Some((h, hist)) => (Some(h), Some(hist), 3),
                    None => (None, None, 2),
                }
            } else {
                (None, None, 3)
            };

            let _ = db.update_video_analysis(
                task.id,
                probe.duration_ms,
                probe.width,
                probe.height,
                &probe.codec,
                probe.bitrate,
                thumb_ok,
                phash_opt.as_deref(),
                hist_opt.as_deref(),
                phash_status,
            );

            let done_now = completed.fetch_add(1, Ordering::Relaxed) + 1;
            if done_now == total_tasks || done_now % 2 == 0 || total_tasks <= 20 {
                emit_progress(
                    &app,
                    "analyze",
                    done_now,
                    total_tasks,
                    format!("解析・サムネイル・重複指紋を生成中 ({done_now} / {total_tasks})"),
                    false,
                );
            }
        });
    };

    match pool {
        Ok(p) => p.install(run_parallel),
        Err(_) => run_parallel(),
    }

    emit_progress(
        &app,
        "done",
        total_tasks,
        total_tasks,
        format!("スキャン完了（{total_tasks}件を処理 / 合計 {total_discovered}件）"),
        true,
    );
}

struct ResetFlagOnDrop(Arc<AtomicBool>);
impl Drop for ResetFlagOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}
