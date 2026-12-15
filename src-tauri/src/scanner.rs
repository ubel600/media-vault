use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use rayon::prelude::*;
use tauri::{AppHandle, Emitter};
use walkdir::WalkDir;

use crate::db::Database;
use crate::media::{
    compute_fast_content_hash, compute_video_fingerprints, generate_thumbnail, is_video_file,
    probe_video,
};
use crate::models::ScanProgress;

#[derive(Debug)]
struct AnalysisTask {
    id: i64,
    path: PathBuf,
    content_hash: Option<String>,
    need_thumb: bool,
    need_phash: bool,
}

fn hash_thumb_path(thumb_dir: &Path, content_hash: &str) -> PathBuf {
    thumb_dir.join(format!("h_{content_hash}.jpg"))
}

fn emit_progress(
    app: &AppHandle,
    phase: &str,
    current: usize,
    total: usize,
    message: String,
    done: bool,
) {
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

/// 指定フォルダ群を高速差分スキャンし、移動・リネーム検知（サムネ・タグ・再生回数・指紋引き継ぎ）と
/// 並列メタデータ・サムネイル・映像指紋生成を実行
pub fn run_scan(
    app: AppHandle,
    db: Arc<Database>,
    thumb_dir: PathBuf,
    folders: Vec<String>,
    scanning_flag: Arc<AtomicBool>,
    cancel_flag: Arc<AtomicBool>,
) {
    let _guard = ResetFlagOnDrop(scanning_flag, cancel_flag.clone());
    cancel_flag.store(false, Ordering::SeqCst);

    if folders.is_empty() {
        emit_progress(
            &app,
            "done",
            0,
            0,
            "スキャン対象のフォルダがありません".into(),
            true,
        );
        return;
    }

    emit_progress(
        &app,
        "discover",
        0,
        0,
        "動画ファイルを検索中...".into(),
        false,
    );

    let mut tasks: Vec<AnalysisTask> = Vec::new();
    let mut total_discovered = 0usize;
    let mut relocated_count = 0usize;
    let mut relocated_ids: HashSet<i64> = HashSet::new();

    // 全フォルダの既存レコードと走査済みパスを保持（フォルダをまたいだ移動を先に引き継ぐため、
    // 削除クリーンアップは全フォルダ走査の後にまとめて行う）
    let mut folder_snapshots: Vec<(
        HashSet<String>,
        std::collections::HashMap<String, (i64, i64, i64, bool, i32, Option<String>)>,
    )> = Vec::new();

    for folder in &folders {
        let root = Path::new(folder);
        if !root.exists() {
            continue;
        }

        let existing = db.get_existing_files_map(folder).unwrap_or_default();
        let mut seen_paths: HashSet<String> = HashSet::new();

        for entry in WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
        {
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

            if let Some(&(id, old_size, old_mtime, thumb_ready, phash_status, ref old_hash)) =
                existing.get(&path_str)
            {
                let thumb_path = thumb_dir.join(format!("{id}.jpg"));
                let thumb_exists = thumb_path.exists();
                let unchanged = old_size == size && old_mtime == mtime;

                // 既存レコードに content_hash が未設定なら 0.2ms で計算して保存＆ハッシュキャッシュ同期
                let current_hash = if unchanged && old_hash.is_some() {
                    old_hash.clone()
                } else {
                    let h = compute_fast_content_hash(path);
                    if let Some(ref hs) = h {
                        let _ = db.set_video_content_hash(id, hs);
                    }
                    h
                };

                if thumb_exists {
                    if let Some(ref hs) = current_hash {
                        let hp = hash_thumb_path(&thumb_dir, hs);
                        if !hp.exists() {
                            let _ = std::fs::copy(&thumb_path, &hp);
                        }
                    }
                }

                // phash_status == 3 が最新の16点指紋＋色彩ヒストグラム完了状態
                if unchanged && thumb_ready && thumb_exists && phash_status == 3 {
                    continue;
                }

                let id_final = if unchanged {
                    id
                } else {
                    match db.upsert_video_basic(&path_str, &filename, folder, size, mtime) {
                        Ok(v) => {
                            if let Some(ref hs) = current_hash {
                                let _ = db.set_video_content_hash(v, hs);
                            }
                            v
                        }
                        Err(_) => continue,
                    }
                };
                tasks.push(AnalysisTask {
                    id: id_final,
                    path: path.to_path_buf(),
                    content_hash: current_hash,
                    need_thumb: !(unchanged && thumb_ready && thumb_exists),
                    need_phash: !(unchanged && phash_status == 3),
                });
            } else {
                // 新規パス発見 → 部分ハッシュで移動・リネームを高速検知
                let content_hash = compute_fast_content_hash(path);

                if let Some(ref hs) = content_hash {
                    if let Ok(Some((moved_id, _old_path, moved_thumb_ready, moved_phash_status))) =
                        db.find_moved_video_by_hash(hs)
                    {
                        // 元の場所から消えた同一動画を発見 → パスだけ更新してサムネ・タグ・再生回数・指紋を全引き継ぎ
                        if db
                            .relocate_video(moved_id, &path_str, &filename, folder, size, mtime)
                            .is_ok()
                        {
                            relocated_ids.insert(moved_id);
                            relocated_count += 1;

                            let id_thumb = thumb_dir.join(format!("{moved_id}.jpg"));
                            if !id_thumb.exists() {
                                let hp = hash_thumb_path(&thumb_dir, hs);
                                if hp.exists() {
                                    let _ = std::fs::copy(&hp, &id_thumb);
                                }
                            }
                            let thumb_ok = moved_thumb_ready && id_thumb.exists();
                            if thumb_ok && moved_phash_status == 3 {
                                continue;
                            }
                            tasks.push(AnalysisTask {
                                id: moved_id,
                                path: path.to_path_buf(),
                                content_hash,
                                need_thumb: !thumb_ok,
                                need_phash: moved_phash_status != 3,
                            });
                            continue;
                        }
                    }
                }

                // 完全新規登録（ただしハッシュキャッシュにサムネイルが残っていれば再利用！）
                if let Ok(id) = db.upsert_video_basic(&path_str, &filename, folder, size, mtime) {
                    let mut restored_thumb = false;
                    if let Some(ref hs) = content_hash {
                        let _ = db.set_video_content_hash(id, hs);
                        let hp = hash_thumb_path(&thumb_dir, hs);
                        if hp.exists() {
                            let id_thumb = thumb_dir.join(format!("{id}.jpg"));
                            if std::fs::copy(&hp, &id_thumb).is_ok() {
                                let _ = db.mark_thumb_ready(id);
                                restored_thumb = true;
                            }
                        }
                    }
                    tasks.push(AnalysisTask {
                        id,
                        path: path.to_path_buf(),
                        content_hash,
                        need_thumb: !restored_thumb,
                        need_phash: true,
                    });
                }
            }
        }

        folder_snapshots.push((seen_paths, existing));
    }

    // ディスクから実際に削除されたファイルを DB から掃除（別フォルダへ移動済みの ID は除外）
    for (seen_paths, existing) in folder_snapshots {
        let removed_ids: Vec<i64> = existing
            .iter()
            .filter(|(p, &(id, _, _, _, _, _))| {
                !seen_paths.contains(*p) && !relocated_ids.contains(&id)
            })
            .map(|(_, &(id, _, _, _, _, _))| id)
            .collect();
        if !removed_ids.is_empty() {
            let _ = db.delete_videos_by_ids(&removed_ids);
            for id in removed_ids {
                let _ = std::fs::remove_file(thumb_dir.join(format!("{id}.jpg")));
                // ※ h_<content_hash>.jpg はキャッシュとして残すことで将来の再移動・再登録時に再利用可能
            }
        }
    }

    let total_tasks = tasks.len();
    if total_tasks == 0 {
        let msg = if relocated_count > 0 {
            format!("スキャン完了（{relocated_count}件の移動を自動引き継ぎ / 合計 {total_discovered}件）")
        } else {
            format!("スキャン完了（{total_discovered}件、変更なし）")
        };
        emit_progress(&app, "done", total_discovered, total_discovered, msg, true);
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

    let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build();
    let completed = Arc::new(AtomicUsize::new(0));

    let run_parallel = || {
        tasks.par_iter().for_each(|task| {
            if cancel_flag.load(Ordering::Relaxed) {
                return;
            }
            let probe = probe_video(&task.path);
            if cancel_flag.load(Ordering::Relaxed) {
                return;
            }
            let thumb_path = thumb_dir.join(format!("{}.jpg", task.id));

            let thumb_state = if task.need_thumb {
                let ok = generate_thumbnail(&task.path, &thumb_path, probe.duration_ms);
                if ok {
                    if let Some(ref hs) = task.content_hash {
                        let _ = std::fs::copy(&thumb_path, hash_thumb_path(&thumb_dir, hs));
                    }
                    1
                } else {
                    2
                }
            } else if thumb_path.exists() {
                1
            } else {
                2
            };

            if cancel_flag.load(Ordering::Relaxed) {
                return;
            }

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
                thumb_state,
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

    let processed = completed.load(Ordering::Relaxed);
    let was_cancelled = cancel_flag.load(Ordering::SeqCst);
    let done_msg = if was_cancelled {
        format!("スキャンを中断しました（{processed} / {total_tasks}件まで保存済み・再スキャンで再開可能）")
    } else if relocated_count > 0 {
        format!(
            "スキャン完了（{total_tasks}件処理・{relocated_count}件の移動を引き継ぎ / 合計 {total_discovered}件）"
        )
    } else {
        format!("スキャン完了（{total_tasks}件を処理 / 合計 {total_discovered}件）")
    };
    emit_progress(&app, "done", processed, total_tasks, done_msg, true);
}

struct ResetFlagOnDrop(Arc<AtomicBool>, Arc<AtomicBool>);
impl Drop for ResetFlagOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
        self.1.store(false, Ordering::SeqCst);
    }
}
