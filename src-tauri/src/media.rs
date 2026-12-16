use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// 動画として認識する拡張子（小文字）
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "webm", "mov", "mkv", "avi", "wmv", "flv", "ts", "mts", "m2ts", "mpg", "mpeg",
    "3gp", "ogv", "rm", "rmvb",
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

/// 動画ファイルの先頭64KB + 中間64KB + 末尾64KB + ファイルサイズから
/// 高速な128bit部分ハッシュを生成（移動・リネーム検知およびサムネイルキャッシュ再利用用）
pub fn compute_fast_content_hash(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();

    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x84222325cbf29ce4;
    let mix = |data: &[u8], a: &mut u64, b: &mut u64| {
        for &byte in data {
            *a ^= byte as u64;
            *a = a.wrapping_mul(0x100000001b3);
            *b = b.wrapping_mul(0x100000001b3) ^ (byte as u64);
        }
    };

    mix(&size.to_le_bytes(), &mut h1, &mut h2);

    const CHUNK: usize = 65536;
    let mut buf = vec![0u8; CHUNK];

    if size <= (CHUNK as u64) * 3 {
        loop {
            let n = file.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            mix(&buf[..n], &mut h1, &mut h2);
        }
    } else {
        let offsets = [0u64, size / 2 - (CHUNK as u64) / 2, size - CHUNK as u64];
        for off in offsets {
            file.seek(SeekFrom::Start(off)).ok()?;
            let n = file.read(&mut buf).ok()?;
            mix(&buf[..n], &mut h1, &mut h2);
        }
    }

    Some(format!("{size:x}_{h1:016x}{h2:016x}"))
}

pub(crate) fn hidden_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// タイムアウト付きで子プロセスを実行し、stdout を安全に回収（破損動画によるハングを完全防止）
fn run_with_timeout(mut cmd: Command, timeout: Duration, capture_stdout: bool) -> Option<(bool, Vec<u8>)> {
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    if capture_stdout {
        cmd.stdout(Stdio::piped());
    } else {
        cmd.stdout(Stdio::null());
    }

    let mut child = cmd.spawn().ok()?;

    // パイプ満杯によるデッドロックを防ぐため、stdout は別スレッドで並列読み込み
    let reader_handle = if capture_stdout {
        child.stdout.take().map(|mut out| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = out.read_to_end(&mut buf);
                buf
            })
        })
    } else {
        None
    };

    let deadline = Instant::now() + timeout;
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };

    let stdout = reader_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    Some((success, stdout))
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

/// ffprobe で動画のメタデータ（長さ・解像度・コーデック・ビットレート）を一括取得（タイムアウト10秒）
pub fn probe_video(path: &Path) -> ProbeInfo {
    let bin = resolve_binary("ffprobe");
    let mut cmd = hidden_command(&bin);
    cmd.args([
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        "-select_streams",
        "v:0",
    ])
    .arg(path);

    let stdout = match run_with_timeout(cmd, Duration::from_secs(10), true) {
        Some((true, out)) => out,
        _ => return ProbeInfo::default(),
    };

    let json: serde_json::Value = match serde_json::from_slice(&stdout) {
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

/// 高速入力シークでサムネイル JPEG (幅320px) を生成（タイムアウト15秒）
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
    let mut cmd = hidden_command(&bin);
    cmd.args([
        "-nostdin",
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
        "scale=320:180:force_original_aspect_ratio=decrease:flags=fast_bilinear",
        "-q:v",
        "4",
    ])
    .arg(thumb_path);

    if matches!(run_with_timeout(cmd, Duration::from_secs(15), false), Some((true, _)))
        && thumb_path.exists()
    {
        return true;
    }

    // シーク失敗時は先頭フレームにフォールバック
    let mut fallback = hidden_command(&bin);
    fallback
        .args(["-nostdin", "-y", "-loglevel", "error", "-i"])
        .arg(video_path)
        .args([
            "-frames:v",
            "1",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "scale=320:180:force_original_aspect_ratio=decrease:flags=fast_bilinear",
            "-q:v",
            "4",
        ])
        .arg(thumb_path);

    matches!(
        run_with_timeout(fallback, Duration::from_secs(15), false),
        Some((true, _))
    ) && thumb_path.exists()
}

/// 5枚サムネイル表示モード用：指定スロット (0..4 → 10%, 30%, 50%, 70%, 90%) の軽量JPEG (幅240px) を生成
/// ※0秒へのフォールバックは行わず、別フレームが確実に取れるよう高速シーク→正確シークの2段階で取得
pub fn generate_scene_thumbnail(
    video_path: &Path,
    thumb_path: &Path,
    duration_ms: i64,
    slot: u8,
) -> bool {
    if let Some(parent) = thumb_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let ratios = [0.10_f64, 0.30, 0.50, 0.70, 0.90];
    let ratio = ratios[(slot as usize).min(4)];
    let seek_sec = if duration_ms > 500 {
        (duration_ms as f64 / 1000.0) * ratio
    } else {
        (slot as f64 + 1.0) * 5.0
    };

    let bin = resolve_binary("ffmpeg");

    // 1. 高速入力シーク（ほとんどのMP4/WebMで数十ミリ秒）
    let mut fast_cmd = hidden_command(&bin);
    fast_cmd
        .args([
            "-nostdin",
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
            "scale=240:135:force_original_aspect_ratio=decrease:flags=fast_bilinear",
            "-q:v",
            "5",
        ])
        .arg(thumb_path);

    if matches!(
        run_with_timeout(fast_cmd, Duration::from_secs(20), false),
        Some((true, _))
    ) && thumb_path.exists()
        && thumb_path.metadata().map(|m| m.len() > 0).unwrap_or(false)
    {
        return true;
    }

    // 2. 入力シークで取れない形式は出力シークで正確に取得
    let _ = std::fs::remove_file(thumb_path);
    let mut accurate_cmd = hidden_command(&bin);
    accurate_cmd
        .args(["-nostdin", "-y", "-loglevel", "error", "-i"])
        .arg(video_path)
        .args([
            "-ss",
            &format!("{seek_sec:.3}"),
            "-frames:v",
            "1",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "scale=240:135:force_original_aspect_ratio=decrease:flags=fast_bilinear",
            "-q:v",
            "5",
        ])
        .arg(thumb_path);

    matches!(
        run_with_timeout(accurate_cmd, Duration::from_secs(30), false),
        Some((true, _))
    ) && thumb_path.exists()
        && thumb_path.metadata().map(|m| m.len() > 0).unwrap_or(false)
}

/// 同一画像が検出されたときの確実な再生成用（ハイブリッド正確シークで 5 地点を確実に別フレームで切り出す）
pub fn regenerate_scene_thumbnail_accurate(
    video_path: &Path,
    thumb_path: &Path,
    duration_ms: i64,
    slot: u8,
) -> bool {
    if let Some(parent) = thumb_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let ratios = [0.10_f64, 0.30, 0.50, 0.70, 0.90];
    let ratio = ratios[(slot as usize).min(4)];
    let seek_sec = if duration_ms > 500 {
        (duration_ms as f64 / 1000.0) * ratio
    } else {
        (slot as f64 + 1.0) * 5.0
    };

    // 目的位置の4秒手前まで入力シーク → 残りを正確に出力シーク（キーフレーム吸着を完全回避）
    let coarse_sec = (seek_sec - 4.0).max(0.0);
    let fine_sec = (seek_sec - coarse_sec).max(0.0);

    let bin = resolve_binary("ffmpeg");
    let _ = std::fs::remove_file(thumb_path);
    let mut cmd = hidden_command(&bin);
    cmd.args(["-nostdin", "-y", "-loglevel", "error"]);
    if coarse_sec > 0.01 {
        cmd.args(["-ss", &format!("{coarse_sec:.3}")]);
    }
    cmd.arg("-i").arg(video_path);
    if fine_sec > 0.01 {
        cmd.args(["-ss", &format!("{fine_sec:.3}")]);
    }
    cmd.args([
        "-frames:v",
        "1",
        "-an",
        "-sn",
        "-dn",
        "-vf",
        "scale=240:135:force_original_aspect_ratio=decrease:flags=fast_bilinear",
        "-q:v",
        "5",
    ])
    .arg(thumb_path);

    matches!(
        run_with_timeout(cmd, Duration::from_secs(30), false),
        Some((true, _))
    ) && thumb_path.exists()
        && thumb_path.metadata().map(|m| m.len() > 0).unwrap_or(false)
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

/// 指定秒の1フレームをメモリパイプで 9x8 RGB24 (216バイト) 取得（タイムアウト8秒）
fn sample_frame_rgb_9x8(bin: &str, video_path: &Path, seek_sec: f64) -> Option<Vec<u8>> {
    let mut cmd = hidden_command(bin);
    cmd.args([
        "-nostdin",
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
    ]);

    let (ok, stdout) = run_with_timeout(cmd, Duration::from_secs(8), true)?;
    if !ok || stdout.len() < 9 * 8 * 3 {
        return None;
    }
    Some(stdout)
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
    // フォールバック変換時は壊れた古いキャッシュを消して確実に再エンコードする
    let _ = std::fs::remove_file(&out_path);

    let tmp_path = transcode_dir.join(format!("{video_id}.tmp.mp4"));
    let bin = resolve_binary("ffmpeg");

    let run_transcode = |include_audio: bool| -> Result<bool, String> {
        let mut cmd = hidden_command(&bin);
        cmd.args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-fflags",
            "+genpts+discardcorrupt",
            "-analyzeduration",
            "5M",
            "-probesize",
            "5M",
            "-i",
        ])
        .arg(src_path)
        .args([
            "-map",
            "0:v:0",
            "-vf",
            "scale=trunc(iw/2)*2:trunc(ih/2)*2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
        ]);
        if include_audio {
            cmd.args([
                "-map",
                "0:a:0?",
                "-c:a",
                "aac",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-b:a",
                "160k",
            ]);
        } else {
            cmd.arg("-an");
        }
        let status = cmd
            .args(["-movflags", "+faststart"])
            .arg(&tmp_path)
            .status()
            .map_err(|e| format!("FFmpeg起動失敗: {e}"))?;
        Ok(status.success() && tmp_path.exists() && tmp_path.metadata().map(|m| m.len() > 0).unwrap_or(false))
    };

    if run_transcode(true)? || run_transcode(false)? {
        let _ = std::fs::rename(&tmp_path, &out_path);
        Ok(out_path)
    } else {
        let _ = std::fs::remove_file(&tmp_path);
        Err("動画の変換再生に失敗しました（外部プレイヤーで開くをお試しください）".into())
    }
}
