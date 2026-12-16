use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::db::Database;
use crate::media::{hidden_command, resolve_binary};

fn guess_video_mime(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/mp4", // QuickTime/MOV は video/mp4 の方が WebView2 で再生されやすい
        "ogv" => "video/ogg",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "ts" | "mts" | "m2ts" => "video/mp2t",
        "mpg" | "mpeg" => "video/mpeg",
        "3gp" => "video/3gpp",
        "rm" | "rmvb" => "application/vnd.rn-realmedia",
        _ => "application/octet-stream",
    }
}

/// ローカルループバック (127.0.0.1) 上に Range ストリーミング完全対応の軽量 HTTP/1.1 サーバーを起動し、
/// 割り当てられたポート番号を返す。
pub fn start_stream_server(db: Arc<Database>, transcode_dir: PathBuf) -> u16 {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("ローカル動画ストリーミングサーバーのバインドに失敗しました");
    let port = std_listener.local_addr().unwrap().port();
    std_listener
        .set_nonblocking(true)
        .expect("nonblocking設定失敗");

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("ストリーミング用 tokio ランタイム起動失敗");

        rt.block_on(async move {
            let listener = TcpListener::from_std(std_listener).expect("TcpListener変換失敗");
            loop {
                if let Ok((stream, _)) = listener.accept().await {
                    let db_c = db.clone();
                    let dir_c = transcode_dir.clone();
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, db_c, dir_c).await;
                    });
                }
            }
        });
    });

    port
}

async fn handle_connection(
    mut stream: TcpStream,
    db: Arc<Database>,
    transcode_dir: PathBuf,
) -> Result<(), std::io::Error> {
    let mut header_buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 1024];

    // HTTP リクエストヘッダー終端 (\r\n\r\n) まで読み込み
    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        header_buf.extend_from_slice(&tmp[..n]);
        if header_buf.windows(4).any(|w| w == b"\r\n\r\n") || header_buf.len() > 16384 {
            break;
        }
    }

    let req_text = String::from_utf8_lossy(&header_buf);
    let mut lines = req_text.lines();
    let request_line = match lines.next() {
        Some(l) => l,
        None => return Ok(()),
    };

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let (path_only, query_str) = match raw_path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_path, ""),
    };

    if method == "OPTIONS" {
        let resp = "HTTP/1.1 204 No Content\r\n\
            Access-Control-Allow-Origin: *\r\n\
            Access-Control-Allow-Methods: GET, HEAD, OPTIONS\r\n\
            Access-Control-Allow-Headers: Range\r\n\
            Connection: close\r\n\r\n";
        stream.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    if method != "GET" && method != "HEAD" {
        let resp = "HTTP/1.1 405 Method Not Allowed\r\nConnection: close\r\n\r\n";
        stream.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    // Range ヘッダー抽出
    let mut range_header: Option<String> = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("range") {
                range_header = Some(v.trim().to_string());
            }
        }
    }

    // リアルタイム fMP4 ストリーミング: /stream/<id>?t=<seconds>
    if let Some(rest) = path_only.strip_prefix("/stream/") {
        return handle_realtime_stream(stream, db, method, rest, query_str).await;
    }

    // パス解決: /video/<id> または /transcoded/<id>.mp4
    let file_path: Option<PathBuf> = if let Some(rest) = path_only.strip_prefix("/transcoded/") {
        rest.trim_end_matches(".mp4")
            .parse::<i64>()
            .ok()
            .map(|id| transcode_dir.join(format!("{id}.mp4")))
    } else if let Some(rest) = path_only.strip_prefix("/video/") {
        rest.trim_matches('/')
            .parse::<i64>()
            .ok()
            .and_then(|id| db.get_video_path(id).ok().flatten())
            .map(PathBuf::from)
    } else {
        None
    };

    let file_path = match file_path {
        Some(p) if p.exists() => p,
        _ => {
            let resp = "HTTP/1.1 404 Not Found\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n";
            stream.write_all(resp.as_bytes()).await?;
            return Ok(());
        }
    };

    let mut file = tokio::fs::File::open(&file_path).await?;
    let file_size = file.metadata().await?.len();
    let mime = guess_video_mime(&file_path);

    if file_size == 0 {
        let resp = format!(
            "HTTP/1.1 200 OK\r\n\
             Content-Type: {mime}\r\n\
             Content-Length: 0\r\n\
             Accept-Ranges: bytes\r\n\
             Access-Control-Allow-Origin: *\r\n\
             Connection: close\r\n\r\n"
        );
        stream.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    // Range パース
    let (status_line, start, end, is_partial) = if let Some(ref rh) = range_header {
        if let Some(spec) = rh.strip_prefix("bytes=") {
            // マルチレンジの先頭のみ処理
            let first = spec.split(',').next().unwrap_or("").trim();
            let mut sp = first.split('-');
            let s_str = sp.next().unwrap_or("").trim();
            let e_str = sp.next().unwrap_or("").trim();

            let start: u64 = if s_str.is_empty() {
                let suffix = e_str.parse::<u64>().unwrap_or(0);
                file_size.saturating_sub(suffix)
            } else {
                s_str.parse::<u64>().unwrap_or(0)
            };

            if start >= file_size {
                let resp = format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\n\
                     Content-Range: bytes */{file_size}\r\n\
                     Access-Control-Allow-Origin: *\r\n\
                     Connection: close\r\n\r\n"
                );
                stream.write_all(resp.as_bytes()).await?;
                return Ok(());
            }

            let end: u64 = if !s_str.is_empty() && !e_str.is_empty() {
                e_str.parse::<u64>().unwrap_or(file_size - 1).min(file_size - 1)
            } else {
                file_size - 1
            };

            ("HTTP/1.1 206 Partial Content", start, end, true)
        } else {
            ("HTTP/1.1 200 OK", 0, file_size - 1, false)
        }
    } else {
        ("HTTP/1.1 200 OK", 0, file_size - 1, false)
    };

    let content_len = end - start + 1;
    let mut headers = format!(
        "{status_line}\r\n\
         Content-Type: {mime}\r\n\
         Accept-Ranges: bytes\r\n\
         Content-Length: {content_len}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Cache-Control: no-cache\r\n\
         Connection: close\r\n"
    );
    if is_partial {
        headers.push_str(&format!("Content-Range: bytes {start}-{end}/{file_size}\r\n"));
    }
    headers.push_str("\r\n");

    stream.write_all(headers.as_bytes()).await?;

    if method == "HEAD" {
        return Ok(());
    }

    if start > 0 {
        file.seek(std::io::SeekFrom::Start(start)).await?;
    }

    // 64KB チャンクで非同期ストリーミング転送（大容量動画でも低メモリ＆超高速シーク）
    let mut remaining = content_len;
    let mut buf = vec![0u8; 65536];
    while remaining > 0 {
        let to_read = (remaining as usize).min(buf.len());
        let n = file.read(&mut buf[..to_read]).await?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n]).await?;
        remaining -= n as u64;
    }

    Ok(())
}

/// クエリ文字列から `t=<seconds>` を抽出
fn parse_start_seconds(query: &str) -> f64 {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "t" {
                if let Ok(sec) = v.parse::<f64>() {
                    if sec.is_finite() && sec > 0.0 {
                        return sec;
                    }
                }
            }
        }
    }
    0.0
}

/// リアルタイム WebM (VP8 + Opus) 変換用 FFmpeg プロセスを起動
/// Chromium / WebView2 がネイティブにライブ再生できる video/webm 形式で出力するため、
/// MSE 不要かつ H.264 プロファイル制約を受けずに .m2ts / .ts / .rm / HEVC 等を確実に再生できる
fn spawn_realtime_ffmpeg(
    src_path: &Path,
    start_sec: f64,
    include_audio: bool,
) -> std::io::Result<Child> {
    let bin = resolve_binary("ffmpeg");
    let mut cmd = hidden_command(&bin);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-fflags",
        "+genpts+discardcorrupt",
        "-analyzeduration",
        "5M",
        "-probesize",
        "5M",
    ]);
    if start_sec > 0.05 {
        cmd.args(["-ss", &format!("{start_sec:.3}")]);
    }
    cmd.arg("-i").arg(src_path);
    // m2ts/ts 等の字幕・余剰データトラックによる失敗を防ぐため映像1本に絞り、
    // 奇数解像度でも yuv420p が落ちないよう偶数サイズへ丸める
    cmd.args([
        "-map",
        "0:v:0",
        "-vf",
        "scale=trunc(iw/2)*2:trunc(ih/2)*2",
        "-c:v",
        "libvpx",
        "-deadline",
        "realtime",
        "-cpu-used",
        "8",
        "-threads",
        "4",
        "-b:v",
        "3000k",
        "-crf",
        "24",
        "-pix_fmt",
        "yuv420p",
        "-g",
        "48",
    ]);
    if include_audio {
        cmd.args([
            "-map",
            "0:a:0?",
            "-c:a",
            "libopus",
            "-ac",
            "2",
            "-ar",
            "48000",
            "-b:a",
            "128k",
        ]);
    } else {
        cmd.arg("-an");
    }
    cmd.args(["-f", "webm", "pipe:1"]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd.spawn()
}

/// 非対応形式 (.m2ts / .ts / .mkv / .avi 等) をディスクキャッシュ無しで
/// リアルタイム fMP4 ストリームとして配信するハンドラ
async fn handle_realtime_stream(
    mut stream: TcpStream,
    db: Arc<Database>,
    method: &str,
    rest: &str,
    query_str: &str,
) -> Result<(), std::io::Error> {
    let video_id = match rest.trim_matches('/').parse::<i64>() {
        Ok(id) => id,
        Err(_) => {
            let resp = "HTTP/1.1 400 Bad Request\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n";
            stream.write_all(resp.as_bytes()).await?;
            return Ok(());
        }
    };

    let video = match db.get_video_by_id(video_id).ok().flatten() {
        Some(v) if Path::new(&v.path).exists() => v,
        _ => {
            let resp = "HTTP/1.1 404 Not Found\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n";
            stream.write_all(resp.as_bytes()).await?;
            return Ok(());
        }
    };

    if method == "HEAD" {
        let resp = "HTTP/1.1 200 OK\r\n\
            Content-Type: video/webm\r\n\
            Accept-Ranges: none\r\n\
            Access-Control-Allow-Origin: *\r\n\
            Cache-Control: no-store\r\n\
            Connection: close\r\n\r\n";
        stream.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    let start_sec = parse_start_seconds(query_str);
    let src_path = PathBuf::from(&video.path);

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
    let err_msg_slot = Arc::new(std::sync::Mutex::new(String::new()));
    let err_slot_c = err_msg_slot.clone();

    // ブロッキングスレッドで FFmpeg の stdout を読み込みチャネルへ送る
    // クライアント切断で rx が drop されると即座に FFmpeg を kill してゾンビ化を防ぐ
    std::thread::spawn(move || {
        let run_once = |include_audio: bool| -> bool {
            let mut child = match spawn_realtime_ffmpeg(&src_path, start_sec, include_audio) {
                Ok(c) => c,
                Err(e) => {
                    if let Ok(mut g) = err_slot_c.lock() {
                        *g = format!("FFmpeg 起動失敗: {e}");
                    }
                    return false;
                }
            };
            let mut stdout = match child.stdout.take() {
                Some(out) => out,
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            };
            let stderr_handle = child.stderr.take().map(|mut err| {
                std::thread::spawn(move || {
                    let mut s = String::new();
                    let _ = err.read_to_string(&mut s);
                    s
                })
            });

            let mut buf = [0u8; 32768];
            let mut sent_any = false;
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        sent_any = true;
                        if tx.blocking_send(buf[..n].to_vec()).is_err() {
                            // クライアント切断 → 即座に FFmpeg 終了
                            let _ = child.kill();
                            let _ = child.wait();
                            return true;
                        }
                    }
                    Err(_) => break,
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            if !sent_any {
                if let Some(h) = stderr_handle {
                    if let Ok(stderr_text) = h.join() {
                        let trimmed = stderr_text.trim().to_string();
                        if !trimmed.is_empty() {
                            if let Ok(mut g) = err_slot_c.lock() {
                                *g = trimmed;
                            }
                        }
                    }
                }
            }
            sent_any
        };

        // 1. まず音声付きで試行
        if run_once(true) {
            return;
        }
        // 2. 空の音声トラック等で 0 バイト失敗した場合は、映像のみ (-an) で自動リトライ
        let _ = run_once(false);
    });

    // 最初のチャンクが届くのを待ってから HTTP 200 を返す
    let first_chunk = match rx.recv().await {
        Some(c) => c,
        None => {
            let err_body = err_msg_slot
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let resp = format!(
                "HTTP/1.1 500 Internal Server Error\r\n\
                 Content-Type: text/plain; charset=utf-8\r\n\
                 Content-Length: {}\r\n\
                 Access-Control-Allow-Origin: *\r\n\
                 Connection: close\r\n\r\n{}",
                err_body.len(),
                err_body
            );
            stream.write_all(resp.as_bytes()).await?;
            return Ok(());
        }
    };

    let headers = "HTTP/1.1 200 OK\r\n\
        Content-Type: video/webm\r\n\
        Accept-Ranges: none\r\n\
        Access-Control-Allow-Origin: *\r\n\
        Cache-Control: no-store\r\n\
        Connection: close\r\n\r\n";
    stream.write_all(headers.as_bytes()).await?;
    stream.write_all(&first_chunk).await?;

    while let Some(chunk) = rx.recv().await {
        if stream.write_all(&chunk).await.is_err() {
            // クライアント切断: rx が drop されて裏の FFmpeg も即終了する
            break;
        }
    }

    Ok(())
}
