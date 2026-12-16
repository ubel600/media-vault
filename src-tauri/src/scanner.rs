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
    compute_fast_content_hash, compute_video_fingerprints, generate_scene_thumbnail,
    generate_thumbnail, is_video_file, probe_video,
};
use crate::models::ScanProgress;

#[derive(Debug)]
struct AnalysisTask {
    id: i64,
    path: PathBuf,
    folder_path: String,
    content_hash: Option<String>,
    need_thumb: bool,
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
    priority_folder: Option<String>,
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
            if total_discovered % 25 == 0 {
                emit_progress(
                    &app,
                    "discover",
                    total_discovered,
                    0,
                    format!("動画ファイルを検索中... ({total_discovered}件発見)"),
                    false,
                );
            }

            if let Some(&(id, old_size, old_mtime, thumb_ready, _phash_status, ref old_hash)) =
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

                // 通常スキャンではサムネイル生成完了を基準にスキップ（超高速化）
                if unchanged && thumb_ready && thumb_exists {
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
                    folder_path: folder.clone(),
                    content_hash: current_hash,
                    need_thumb: !(unchanged && thumb_ready && thumb_exists),
                });
            } else {
                // 新規パス発見 → 部分ハッシュで移動・リネームを高速検知
                let content_hash = compute_fast_content_hash(path);

                if let Some(ref hs) = content_hash {
                    if let Ok(Some((moved_id, _old_path, moved_thumb_ready, _moved_phash_status))) =
                        db.find_moved_video_by_hash(hs)
                    {
                        // 元の場所から消えた同一動画を発見 → パスだけ更新してサムネ・タグ・再生回数・解析データを全引き継ぎ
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
                            if thumb_ok {
                                continue;
                            }
                            tasks.push(AnalysisTask {
                                id: moved_id,
                                path: path.to_path_buf(),
                                folder_path: folder.clone(),
                                content_hash,
                                need_thumb: !thumb_ok,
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
                        folder_path: folder.clone(),
                        content_hash,
                        need_thumb: !restored_thumb,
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
        format!("サムネイル・動画情報を高速生成中 (0 / {total_tasks})"),
        false,
    );

    // 適度な並列度（最大6スレッド）で FFmpeg / FFprobe を並列実行して最速化
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 6))
        .unwrap_or(4);

    let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build();
    let completed = Arc::new(AtomicUsize::new(0));

    // 表示中の優先フォルダがあれば先に処理し、残りを続けて処理する（Rayon の Work-Stealing で後回しにならないように分離）
    let (priority_tasks, other_tasks): (Vec<AnalysisTask>, Vec<AnalysisTask>) =
        if let Some(ref pf) = priority_folder {
            tasks.into_iter().partition(|t| &t.folder_path == pf)
        } else {
            (Vec::new(), tasks)
        };

    let process_slice = |slice: &[AnalysisTask]| {
        slice.par_iter().for_each(|task| {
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

            let _ = db.update_video_basic_analysis(
                task.id,
                probe.duration_ms,
                probe.width,
                probe.height,
                &probe.codec,
                probe.bitrate,
                thumb_state,
            );

            let done_now = completed.fetch_add(1, Ordering::Relaxed) + 1;
            if done_now == total_tasks || done_now % 2 == 0 || total_tasks <= 20 {
                emit_progress(
                    &app,
                    "analyze",
                    done_now,
                    total_tasks,
                    format!("サムネイル・動画情報を高速生成中 ({done_now} / {total_tasks})"),
                    false,
                );
            }
        });
    };

    let run_parallel = || {
        if !priority_tasks.is_empty() {
            process_slice(&priority_tasks);
        }
        if !other_tasks.is_empty() && !cancel_flag.load(Ordering::Relaxed) {
            process_slice(&other_tasks);
        }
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

/// 重複検出用の映像データ（16点フレーム＋色彩分布）を未解析の動画だけ並列生成
pub fn run_duplicate_analysis(
    app: AppHandle,
    db: Arc<Database>,
    scanning_flag: Arc<AtomicBool>,
    cancel_flag: Arc<AtomicBool>,
) {
    let _guard = ResetFlagOnDrop(scanning_flag, cancel_flag.clone());
    cancel_flag.store(false, Ordering::SeqCst);

    let targets = match db.list_videos_needing_duplicate_analysis() {
        Ok(list) => list,
        Err(err) => {
            emit_progress(&app, "done", 0, 0, format!("重複解析の準備に失敗: {err}"), true);
            return;
        }
    };

    let total = targets.len();
    if total == 0 {
        emit_progress(
            &app,
            "done",
            0,
            0,
            "すべての動画の重複チェック用データは解析済みです".into(),
            true,
        );
        return;
    }

    emit_progress(
        &app,
        "duplicate_analyze",
        0,
        total,
        format!("重複チェック用データを解析中 (0 / {total})"),
        false,
    );

    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 6))
        .unwrap_or(4);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build();
    let completed = Arc::new(AtomicUsize::new(0));

    let run_parallel = || {
        targets.par_iter().for_each(|(id, path_str, duration_ms)| {
            if cancel_flag.load(Ordering::Relaxed) {
                return;
            }
            let path = Path::new(path_str);
            if !path.exists() {
                return;
            }
            let dur = if *duration_ms > 0 {
                *duration_ms
            } else {
                probe_video(path).duration_ms
            };

            let (phash_opt, hist_opt, status) = match compute_video_fingerprints(path, dur) {
                Some((h, hist)) => (Some(h), Some(hist), 3),
                None => (None, None, 2),
            };

            let _ = db.update_video_duplicate_data(
                *id,
                phash_opt.as_deref(),
                hist_opt.as_deref(),
                status,
            );

            let done_now = completed.fetch_add(1, Ordering::Relaxed) + 1;
            if done_now == total || done_now % 2 == 0 || total <= 20 {
                emit_progress(
                    &app,
                    "duplicate_analyze",
                    done_now,
                    total,
                    format!("重複チェック用データを解析中 ({done_now} / {total})"),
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
    let msg = if was_cancelled {
        format!("重複解析を中断しました（{processed} / {total}件まで保存済み）")
    } else {
        format!("重複チェック用データの解析が完了しました（{processed}件）")
    };
    emit_progress(&app, "done", processed, total, msg, true);
}

/// 未生成の 5 枚サムネイルをバックグラウンドで並列一括生成（表示中フォルダ優先・中断対応）
pub fn run_multi_thumb_generation(
    app: AppHandle,
    db: Arc<Database>,
    thumb_dir: PathBuf,
    priority_folder: Option<String>,
    scanning_flag: Arc<AtomicBool>,
    cancel_flag: Arc<AtomicBool>,
) {
    let _guard = ResetFlagOnDrop(scanning_flag, cancel_flag.clone());
    cancel_flag.store(false, Ordering::SeqCst);

    let all_videos = match db.list_videos_for_multi_thumbs() {
        Ok(v) => v,
        Err(err) => {
            emit_progress(&app, "done", 0, 0, format!("5枚サムネ準備エラー: {err}"), true);
            return;
        }
    };

    // 5枚のうち1枚でも欠けている動画だけを抽出
    let pending: Vec<(i64, String, String, i64)> = all_videos
        .into_iter()
        .filter(|(id, path_str, _, _)| {
            if !Path::new(path_str).exists() {
                return false;
            }
            (0..5u8).any(|slot| !thumb_dir.join(format!("m_{id}_{slot}.jpg")).exists())
        })
        .collect();

    let total = pending.len();
    if total == 0 {
        emit_progress(
            &app,
            "done",
            0,
            0,
            "すべての動画の 5 枚サムネイルは生成済みです".into(),
            true,
        );
        return;
    }

    emit_progress(
        &app,
        "multi_thumb",
        0,
        total,
        format!("5枚サムネイルをバックグラウンド生成中 (0 / {total})"),
        false,
    );

    let (priority_list, other_list): (Vec<_>, Vec<_>) = if let Some(ref pf) = priority_folder {
        pending.into_iter().partition(|(_, _, fp, _)| fp == pf)
    } else {
        (Vec::new(), pending)
    };

    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 4))
        .unwrap_or(3);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build();
    let completed = Arc::new(AtomicUsize::new(0));

    let process_slice = |slice: &[(i64, String, String, i64)]| {
        slice.par_iter().for_each(|(id, path_str, _, duration_ms)| {
            if cancel_flag.load(Ordering::Relaxed) {
                return;
            }
            let p = Path::new(path_str);
            let dur = if *duration_ms > 500 {
                *duration_ms
            } else {
                probe_video(p).duration_ms
            };

            for slot in 0..5u8 {
                if cancel_flag.load(Ordering::Relaxed) {
                    return;
                }
                let out = thumb_dir.join(format!("m_{id}_{slot}.jpg"));
                if !out.exists() {
                    let _ = generate_scene_thumbnail(p, &out, dur, slot);
                }
            }

            let done_now = completed.fetch_add(1, Ordering::Relaxed) + 1;
            if done_now == total || done_now % 2 == 0 || total <= 20 {
                emit_progress(
                    &app,
                    "multi_thumb",
                    done_now,
                    total,
                    format!("5枚サムネイルをバックグラウンド生成中 ({done_now} / {total})"),
                    false,
                );
            }
        });
    };

    let run_parallel = || {
        if !priority_list.is_empty() {
            process_slice(&priority_list);
        }
        if !other_list.is_empty() && !cancel_flag.load(Ordering::Relaxed) {
            process_slice(&other_list);
        }
    };

    match pool {
        Ok(p) => p.install(run_parallel),
        Err(_) => run_parallel(),
    }

    let processed = completed.load(Ordering::Relaxed);
    let was_cancelled = cancel_flag.load(Ordering::SeqCst);
    let msg = if was_cancelled {
        format!("5枚サムネイル生成を中断しました（{processed} / {total}件まで保存済み）")
    } else {
        format!("5枚サムネイルの一括生成が完了しました（{processed}件）")
    };
    emit_progress(&app, "done", processed, total, msg, true);
}

struct ResetFlagOnDrop(Arc<AtomicBool>, Arc<AtomicBool>);
impl Drop for ResetFlagOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
        self.1.store(false, Ordering::SeqCst);
    }
}
