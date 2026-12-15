use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// 動画として認識する拡張子（小文字）
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "webm", "mov", "mkv", "avi", "wmv", "flv", "ts", "mts", "m2ts", "mpg", "mpeg",
    "3gp", "ogv",
];

/// WebView2 の <video> で直接ネイティブ再生しやすい拡張子
pub fn is_web_native_video(path: &str) -> bool {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "mp4" | "m4v" | "webm" | "mov" | "ogv")
}

pub fn is_video_file(path: &Path) -> bool {
    let ext = match path.extension().and_then(|e| e.to_str()) {
        Some(e) => e.to_ascii_lowercase(),
        None => return false,
    };
    VIDEO_EXTENSIONS.contains(&ext.as_str())
}

fn hidden_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// EXE横のバイナリを優先し、なければ PATH のバイナリ名を返す
pub fn resolve_binary(name: &str) -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join(format!("{name}.exe"));
            if candidate.exists() {
                return candidate.to_string_lossy().to_string();
            }
        }
    }
    name.to_string()
}

pub fn check_ffmpeg_available() -> bool {
    let bin = resolve_binary("ffmpeg");
    hidden_command(&bin)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[derive(Debug, Default, Clone)]
pub struct ProbeInfo {
    pub duration_ms: i64,
    pub width: i32,
    pub height: i32,
    pub codec: String,
    pub bitrate: i64,
}

/// ffprobe で動画のメタデータ（長さ・解像度・コーデック・ビットレート）を一括取得
pub fn probe_video(path: &Path) -> ProbeInfo {
    let bin = resolve_binary("ffprobe");
    let output = hidden_command(&bin)
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            "-select_streams",
            "v:0",
        ])
        .arg(path)
        .output();

    let output = match output {
        Ok(o) if o.status.success() => o,
        _ => return ProbeInfo::default(),
    };

    let json: serde_json::Value = match serde_json::from_slice(&output.stdout) {
        Ok(v) => v,
        Err(_) => return ProbeInfo::default(),
    };

    let mut info = ProbeInfo::default();

    if let Some(fmt) = json.get("format") {
        if let Some(dur_str) = fmt.get("duration").and_then(|v| v.as_str()) {
            if let Ok(sec) = dur_str.parse::<f64>() {
                if sec.is_finite() && sec > 0.0 {
                    info.duration_ms = (sec * 1000.0).round() as i64;
                }
            }
        }
        if let Some(br_str) = fmt.get("bit_rate").and_then(|v| v.as_str()) {
            if let Ok(br) = br_str.parse::<i64>() {
                info.bitrate = br;
            }
        }
    }

    if let Some(stream) = json
        .get("streams")
        .and_then(|s| s.as_array())
        .and_then(|arr| arr.first())
    {
        info.width = stream.get("width").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        info.height = stream.get("height").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        info.codec = stream
            .get("codec_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        // 回転メタデータ（スマホ縦動画の90度/270度回転）を考慮
        let rotation = stream
            .get("tags")
            .and_then(|t| t.get("rotate"))
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<i32>().ok())
            .or_else(|| {
                stream
                    .get("side_data_list")
                    .and_then(|arr| arr.as_array())
                    .and_then(|arr| {
                        arr.iter()
                            .find_map(|d| d.get("rotation").and_then(|r| r.as_i64()))
                    })
                    .map(|r| r as i32)
            })
            .unwrap_or(0);

        if rotation.abs() == 90 || rotation.abs() == 270 {
            std::mem::swap(&mut info.width, &mut info.height);
        }

        if info.duration_ms == 0 {
            if let Some(dur_str) = stream.get("duration").and_then(|v| v.as_str()) {
                if let Ok(sec) = dur_str.parse::<f64>() {
                    if sec.is_finite() && sec > 0.0 {
                        info.duration_ms = (sec * 1000.0).round() as i64;
                    }
                }
            }
        }
    }

    info
}

/// 高速入力シークでサムネイル JPEG (幅320px) を生成
pub fn generate_thumbnail(video_path: &Path, thumb_path: &Path, duration_ms: i64) -> bool {
    if let Some(parent) = thumb_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let seek_sec = if duration_ms > 3000 {
        (duration_ms as f64 / 1000.0) * 0.15
    } else if duration_ms > 0 {
        (duration_ms as f64 / 1000.0) * 0.5
    } else {
        1.0
    };

    let bin = resolve_binary("ffmpeg");
    let status = hidden_command(&bin)
        .args([
            "-y",
            "-loglevel",
            "error",
            "-ss",
            &format!("{seek_sec:.3}"),
            "-i",
        ])
        .arg(video_path)
        .args([
            "-frames:v",
            "1",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "scale=320:-2:flags=fast_bilinear",
            "-q:v",
            "4",
        ])
        .arg(thumb_path)
        .status();

    if status.map(|s| s.success()).unwrap_or(false) && thumb_path.exists() {
        return true;
    }

    // シーク失敗時は先頭フレームにフォールバック
    let fallback = hidden_command(&bin)
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(video_path)
        .args([
            "-frames:v",
            "1",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "scale=320:-2:flags=fast_bilinear",
            "-q:v",
            "4",
        ])
        .arg(thumb_path)
        .status();

    fallback.map(|s| s.success()).unwrap_or(false) && thumb_path.exists()
}

/// 指定秒数のフレームからサムネイル JPEG (幅320px) を生成して上書き
pub fn generate_thumbnail_at(video_path: &Path, thumb_path: &Path, time_sec: f64) -> Result<(), String> {
    if let Some(parent) = thumb_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let sec = time_sec.max(0.0);
    let bin = resolve_binary("ffmpeg");
    let status = hidden_command(&bin)
        .args([
            "-y",
            "-loglevel",
            "error",
            "-ss",
            &format!("{sec:.3}"),
            "-i",
        ])
        .arg(video_path)
        .args([
            "-frames:v",
            "1",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "scale=320:-2:flags=lanczos",
            "-q:v",
            "3",
        ])
        .arg(thumb_path)
        .status()
        .map_err(|e| format!("FFmpeg起動失敗: {e}"))?;

    if status.success() && thumb_path.exists() {
        Ok(())
    } else {
        Err("指定位置のフレームからサムネイルを生成できませんでした".into())
    }
}

/// 任意の画像ファイルからサムネイル JPEG (幅320px) を生成して上書き
pub fn generate_thumbnail_from_image(image_path: &Path, thumb_path: &Path) -> Result<(), String> {
    if let Some(parent) = thumb_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let bin = resolve_binary("ffmpeg");
    let status = hidden_command(&bin)
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(image_path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=320:-2:flags=lanczos",
            "-q:v",
            "3",
        ])
        .arg(thumb_path)
        .status()
        .map_err(|e| format!("FFmpeg起動失敗: {e}"))?;

    if status.success() && thumb_path.exists() {
        Ok(())
    } else {
        Err("画像ファイルからサムネイルを生成できませんでした".into())
    }
}

/// 9x8 の RGB24 フレーム（216バイト）から 64bit dHash と 32ビン色彩ヒストグラムを加算
fn analyze_rgb_9x8(bytes: &[u8], hist_bins: &mut [u32; 32]) -> Option<u64> {
    if bytes.len() < 9 * 8 * 3 {
        return None;
    }
    let mut gray = [0u8; 72];
    for i in 0..72 {
        let r = bytes[i * 3] as u32;
        let g = bytes[i * 3 + 1] as u32;
        let b = bytes[i * 3 + 2] as u32;
        gray[i] = ((77 * r + 150 * g + 29 * b) >> 8) as u8;

        // 32ビン色彩ヒストグラム (R:4段階 x G:4段階 x B:2段階)
        let bin = (((r >> 6) & 3) << 3) | (((g >> 6) & 3) << 1) | ((b >> 7) & 1);
        hist_bins[bin as usize] += 1;
    }

    let mut hash: u64 = 0;
    let mut bit: u32 = 0;
    for y in 0..8 {
        let row = y * 9;
        for x in 0..8 {
            if gray[row + x] > gray[row + x + 1] {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    Some(hash)
}

/// 指定秒の1フレームをメモリパイプで 9x8 RGB24 (216バイト) 取得
fn sample_frame_rgb_9x8(bin: &str, video_path: &Path, seek_sec: f64) -> Option<Vec<u8>> {
    let output = hidden_command(bin)
        .args([
            "-loglevel",
            "error",
            "-ss",
            &format!("{seek_sec:.3}"),
            "-i",
        ])
        .arg(video_path)
        .args([
            "-frames:v",
            "1",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "scale=9:8:flags=area,format=rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .ok()?;

    if !output.status.success() || output.stdout.len() < 9 * 8 * 3 {
        return None;
    }
    Some(output.stdout)
}

/// 動画の16地点（5%〜95%）から：
/// 1) 16フレームの 64bit dHash 列（256文字HEX）
/// 2) 32ビン正規化カラーヒストグラム（64文字HEX）
/// を一括生成。解像度違い・広告挿入・黒帯/クロップに強い3方式照合の土台となる。
pub fn compute_video_fingerprints(video_path: &Path, duration_ms: i64) -> Option<(String, String)> {
    let bin = resolve_binary("ffmpeg");
    let duration_sec = (duration_ms as f64 / 1000.0).max(0.5);
    const SAMPLES: usize = 16;

    let mut hashes = Vec::with_capacity(SAMPLES);
    let mut hist_bins = [0u32; 32];

    for idx in 0..SAMPLES {
        let ratio = 0.05 + (0.90 * idx as f64) / ((SAMPLES - 1) as f64);
        let sec = (duration_sec * ratio).max(0.0);
        let frame = sample_frame_rgb_9x8(&bin, video_path, sec)
            .or_else(|| sample_frame_rgb_9x8(&bin, video_path, 0.0));
        if let Some(rgb) = frame {
            if let Some(h) = analyze_rgb_9x8(&rgb, &mut hist_bins) {
                hashes.push(h);
            }
        }
    }

    if hashes.is_empty() {
        return None;
    }

    let mut phash_hex = String::with_capacity(hashes.len() * 16);
    for h in &hashes {
        phash_hex.push_str(&format!("{h:016x}"));
    }

    // 32ビンを合計255ベースに正規化して64文字HEX化
    let total_px: u32 = hist_bins.iter().sum();
    let mut hist_hex = String::with_capacity(64);
    for &cnt in &hist_bins {
        let norm = if total_px > 0 {
            ((cnt as u64 * 255) / total_px as u64).min(255) as u8
        } else {
            0
        };
        hist_hex.push_str(&format!("{norm:02x}"));
    }

    Some((phash_hex, hist_hex))
}

/// ブラウザ非対応形式の動画を再生用一時キャッシュ（MP4）に変換
pub fn prepare_playable_mp4(
    video_id: i64,
    src_path: &Path,
    transcode_dir: &Path,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(transcode_dir)
        .map_err(|e| format!("キャッシュフォルダ作成失敗: {e}"))?;
    let out_path = transcode_dir.join(format!("{video_id}.mp4"));
    if out_path.exists() && out_path.metadata().map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(out_path);
    }

    let tmp_path = transcode_dir.join(format!("{video_id}.tmp.mp4"));
    let bin = resolve_binary("ffmpeg");

    // 1. まず映像コピー + 音声AAC の超高速リマックスを試行
    let remux = hidden_command(&bin)
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(src_path)
        .args([
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movflags",
            "+faststart",
        ])
        .arg(&tmp_path)
        .status();

    if remux.map(|s| s.success()).unwrap_or(false) && tmp_path.exists() {
        let _ = std::fs::rename(&tmp_path, &out_path);
        return Ok(out_path);
    }

    // 2. リマックス非対応コーデックなら ultrafast で高速トランスコード
    let transcode = hidden_command(&bin)
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(src_path)
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movflags",
            "+faststart",
        ])
        .arg(&tmp_path)
        .status()
        .map_err(|e| format!("FFmpeg起動失敗: {e}"))?;

    if transcode.success() && tmp_path.exists() {
        let _ = std::fs::rename(&tmp_path, &out_path);
        Ok(out_path)
    } else {
        let _ = std::fs::remove_file(&tmp_path);
        Err("動画の変換再生に失敗しました（外部プレイヤーで開くをお試しください）".into())
    }
}
