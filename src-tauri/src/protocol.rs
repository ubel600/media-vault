use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use tauri::http::{header, Request, Response, StatusCode};
use tauri::{AppHandle, Emitter};

use crate::db::Database;
use crate::media::{generate_scene_thumbnail, probe_video, regenerate_scene_thumbnail_accurate};

/// 5枚サムネイルのオンデマンド生成を最大同時 4 並列に制限し、CPU飽和・タイムアウトを防止する制御器
pub struct MultiThumbLimiter {
    state: Mutex<usize>,
    cvar: Condvar,
    max_concurrent: usize,
    /// この起動中に同一画像修復を実行済みの動画 ID（静止画動画での無限再生成を防止）
    repaired_ids: Mutex<HashSet<i64>>,
}

impl MultiThumbLimiter {
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            state: Mutex::new(0),
            cvar: Condvar::new(),
            max_concurrent: max_concurrent.max(1),
            repaired_ids: Mutex::new(HashSet::new()),
        }
    }

    fn acquire(&self) -> Permit<'_> {
        let mut active = self.state.lock().unwrap();
        while *active >= self.max_concurrent {
            active = self.cvar.wait(active).unwrap();
        }
        *active += 1;
        Permit { limiter: self }
    }

    fn mark_repaired_once(&self, video_id: i64) -> bool {
        let mut set = self.repaired_ids.lock().unwrap();
        set.insert(video_id)
    }
}

struct Permit<'a> {
    limiter: &'a MultiThumbLimiter,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut active = self.limiter.state.lock().unwrap();
        *active = active.saturating_sub(1);
        self.limiter.cvar.notify_one();
    }
}

/// 同じ動画の他スロットと完全に同じバイト列（画像）になっていないか検査
fn has_duplicate_slot_image(thumb_dir: &Path, id: i64, slot: u8, current_bytes: &[u8]) -> bool {
    if current_bytes.is_empty() {
        return true;
    }
    for other in 0..5u8 {
        if other == slot {
            continue;
        }
        let other_path = thumb_dir.join(format!("m_{id}_{other}.jpg"));
        if let Ok(meta) = std::fs::metadata(&other_path) {
            if meta.len() as usize == current_bytes.len() {
                if let Ok(other_bytes) = std::fs::read(&other_path) {
                    if other_bytes == current_bytes {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// 拡張子から動画の MIME タイプを判定
fn guess_video_mime(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "ogv" => "video/ogg",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "ts" | "mts" | "m2ts" => "video/mp2t",
        "mpg" | "mpeg" => "video/mpeg",
        "3gp" => "video/3gpp",
        _ => "application/octet-stream",
    }
}

/// thumb://localhost/<id>.jpg または thumb://localhost/multi/<id>/<slot>.jpg
/// キャッシュ済みサムネイルを高速配信（multi は同時4並列制限付きオンデマンド生成＋同一画像自動修復）
pub fn handle_thumb_protocol(
    app: &AppHandle,
    db: &Arc<Database>,
    thumb_dir: &Path,
    limiter: &MultiThumbLimiter,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let uri_path = request.uri().path().trim_start_matches('/');
    if uri_path.is_empty() || uri_path.contains('\\') || uri_path.contains("..") {
        return Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .body(Vec::new())
            .unwrap();
    }

    // 5枚サムネイル表示モード: multi/<id>/<slot>.jpg
    if let Some(rest) = uri_path.strip_prefix("multi/") {
        let mut parts = rest.split('/');
        let id = match parts.next().and_then(|s| s.parse::<i64>().ok()) {
            Some(v) => v,
            None => {
                return Response::builder()
                    .status(StatusCode::BAD_REQUEST)
                    .body(Vec::new())
                    .unwrap();
            }
        };
        let slot_str = parts.next().unwrap_or("").trim_end_matches(".jpg");
        let slot = match slot_str.parse::<u8>().ok().filter(|&s| s < 5) {
            Some(v) => v,
            None => {
                return Response::builder()
                    .status(StatusCode::BAD_REQUEST)
                    .body(Vec::new())
                    .unwrap();
            }
        };

        let cache_file = thumb_dir.join(format!("m_{id}_{slot}.jpg"));

        // 1. キャッシュ未生成ならセマフォ制御下で生成
        if !cache_file.exists() {
            let _permit = limiter.acquire();
            if !cache_file.exists() {
                if let Ok(Some((video_path, duration_ms))) = db.get_video_path_and_duration(id) {
                    let p = Path::new(&video_path);
                    if p.exists() {
                        let effective_dur = if duration_ms > 500 {
                            duration_ms
                        } else {
                            probe_video(p).duration_ms
                        };
                        let _ = generate_scene_thumbnail(p, &cache_file, effective_dur, slot);
                    }
                }
            }
        }

        // 2. 表示時チェック：他のスロットと完全に同じ画像になっていたら自動再生成（1動画1回まで）
        if let Ok(bytes) = std::fs::read(&cache_file) {
            if has_duplicate_slot_image(thumb_dir, id, slot, &bytes)
                && limiter.mark_repaired_once(id)
            {
                let _permit = limiter.acquire();
                if let Ok(Some((video_path, duration_ms))) = db.get_video_path_and_duration(id) {
                    let p = Path::new(&video_path);
                    if p.exists() {
                        let effective_dur = if duration_ms > 500 {
                            duration_ms
                        } else {
                            probe_video(p).duration_ms
                        };
                        for s in 0..5u8 {
                            let target = thumb_dir.join(format!("m_{id}_{s}.jpg"));
                            let _ = regenerate_scene_thumbnail_accurate(
                                p,
                                &target,
                                effective_dur,
                                s,
                            );
                        }
                        let _ = app.emit("thumbnail-updated", id);
                    }
                }
            }
        }

        return match std::fs::read(&cache_file) {
            Ok(bytes) => Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "image/jpeg")
                .header(header::CACHE_CONTROL, "no-cache")
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(bytes)
                .unwrap(),
            Err(_) => Response::builder()
                .status(StatusCode::NOT_FOUND)
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(Vec::new())
                .unwrap(),
        };
    }

    // 通常サムネイル: <id>.jpg (パス貫通防止のためスラッシュ不可)
    if uri_path.contains('/') {
        return Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .body(Vec::new())
            .unwrap();
    }

    let file_path = thumb_dir.join(uri_path);
    match std::fs::read(&file_path) {
        Ok(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/jpeg")
            .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(bytes)
            .unwrap(),
        Err(_) => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(Vec::new())
            .unwrap(),
    }
}

/// media://localhost/<id> または media://localhost/transcoded/<id>
/// HTTP Range リクエスト (206 Partial Content) 完全対応で巨大動画も瞬時に再生・シーク可能
pub fn handle_media_protocol(
    db: &Arc<Database>,
    transcode_dir: &Path,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let uri_path = request.uri().path().trim_start_matches('/');

    let file_path: PathBuf = if let Some(rest) = uri_path.strip_prefix("transcoded/") {
        let id_str = rest.trim_end_matches(".mp4");
        match id_str.parse::<i64>() {
            Ok(id) => transcode_dir.join(format!("{id}.mp4")),
            Err(_) => {
                return Response::builder()
                    .status(StatusCode::BAD_REQUEST)
                    .body(Vec::new())
                    .unwrap();
            }
        }
    } else {
        let id_str = uri_path.split('/').next().unwrap_or("");
        match id_str.parse::<i64>() {
            Ok(id) => match db.get_video_path(id) {
                Ok(Some(p)) => PathBuf::from(p),
                _ => {
                    return Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .body(Vec::new())
                        .unwrap();
                }
            },
            Err(_) => {
                return Response::builder()
                    .status(StatusCode::BAD_REQUEST)
                    .body(Vec::new())
                    .unwrap();
            }
        }
    };

    let mut file = match File::open(&file_path) {
        Ok(f) => f,
        Err(_) => {
            return Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Vec::new())
                .unwrap();
        }
    };

    let file_size = match file.metadata() {
        Ok(m) => m.len(),
        Err(_) => {
            return Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(Vec::new())
                .unwrap();
        }
    };

    let mime = guess_video_mime(&file_path);

    // 1回のレスポンスの最大チャンクサイズ (4MB) でメモリ使用量を抑えつつ高速ストリーミング
    const MAX_CHUNK: u64 = 4 * 1024 * 1024;

    if let Some(range_val) = request.headers().get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some(bytes_spec) = range_val.strip_prefix("bytes=") {
            let mut parts = bytes_spec.split('-');
            let start_str = parts.next().unwrap_or("").trim();
            let end_str = parts.next().unwrap_or("").trim();

            let start: u64 = if start_str.is_empty() {
                // suffix-byte-range: bytes=-500
                let suffix = end_str.parse::<u64>().unwrap_or(0);
                file_size.saturating_sub(suffix)
            } else {
                start_str.parse::<u64>().unwrap_or(0)
            };

            if start >= file_size {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{file_size}"))
                    .body(Vec::new())
                    .unwrap();
            }

            let requested_end = if !start_str.is_empty() && !end_str.is_empty() {
                end_str.parse::<u64>().unwrap_or(file_size - 1)
            } else {
                file_size - 1
            };

            let end = requested_end
                .min(file_size - 1)
                .min(start.saturating_add(MAX_CHUNK - 1));
            let chunk_len = (end - start + 1) as usize;

            if file.seek(SeekFrom::Start(start)).is_err() {
                return Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .body(Vec::new())
                    .unwrap();
            }

            let mut buf = vec![0u8; chunk_len];
            let mut read_total = 0usize;
            while read_total < chunk_len {
                match file.read(&mut buf[read_total..]) {
                    Ok(0) => break,
                    Ok(n) => read_total += n,
                    Err(_) => break,
                }
            }
            buf.truncate(read_total);
            let actual_end = start + (read_total as u64).saturating_sub(1);

            return Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{actual_end}/{file_size}"),
                )
                .header(header::CONTENT_LENGTH, read_total.to_string())
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(buf)
                .unwrap();
        }
    }

    // Range ヘッダーなしの場合も先頭チャンクまたは全体（小さい場合）を返す
    let read_len = file_size.min(MAX_CHUNK) as usize;
    let mut buf = vec![0u8; read_len];
    let mut read_total = 0usize;
    while read_total < read_len {
        match file.read(&mut buf[read_total..]) {
            Ok(0) => break,
            Ok(n) => read_total += n,
            Err(_) => break,
        }
    }
    buf.truncate(read_total);

    if (read_total as u64) < file_size {
        let end = (read_total as u64).saturating_sub(1);
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(
                header::CONTENT_RANGE,
                format!("bytes 0-{end}/{file_size}"),
            )
            .header(header::CONTENT_LENGTH, read_total.to_string())
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(buf)
            .unwrap()
    } else {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, read_total.to_string())
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(buf)
            .unwrap()
    }
}
