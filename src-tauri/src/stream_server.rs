use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::db::Database;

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
    let path_only = raw_path.split('?').next().unwrap_or("/");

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
