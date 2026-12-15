use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

use crate::models::{UpdateCheckResult, UpdateConfig};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

fn hidden_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// 起動時に前回アップデートの残骸 (MediaVault.exe.old / .new) を掃除
pub fn cleanup_old_binaries() {
    if let Ok(exe) = std::env::current_exe() {
        let old_path = exe.with_extension("exe.old");
        let new_path = exe.with_extension("exe.new");
        if old_path.exists() {
            let _ = std::fs::remove_file(&old_path);
        }
        if new_path.exists() {
            let _ = std::fs::remove_file(&new_path);
        }
    }
}

/// SemVer 風バージョン文字列 ("v1.2.3" / "1.2.3") を (major, minor, patch) にパース
fn parse_semver(v: &str) -> (u64, u64, u64) {
    let cleaned = v.trim().trim_start_matches(['v', 'V']);
    let core = cleaned.split('-').next().unwrap_or(cleaned);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    parse_semver(latest) > parse_semver(current)
}

/// GitHub Releases API から最新リリース情報を取得して更新有無を判定
pub fn check_github_release(config: &UpdateConfig) -> Result<UpdateCheckResult, String> {
    let repo = config.github_repo.trim().trim_matches('/');
    if repo.is_empty() || !repo.contains('/') {
        return Err("GitHub リポジトリを「ユーザー名/リポジトリ名」の形式で設定してください".into());
    }

    let api_url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let mut cmd = hidden_command("curl.exe");
    cmd.args([
        "-fsSL",
        "--max-time",
        "15",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        "User-Agent: MediaVault-Updater",
    ]);

    if let Some(ref token) = config.github_token {
        let t = token.trim();
        if !t.is_empty() {
            cmd.args(["-H", &format!("Authorization: Bearer {t}")]);
        }
    }

    cmd.arg(&api_url);

    let output = cmd
        .output()
        .map_err(|e| format!("通信コマンド (curl.exe) の起動に失敗しました: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "GitHub Releases の取得に失敗しました（リポジトリ名・公開設定・通信環境を確認してください）: {}",
            stderr.trim()
        ));
    }

    let json: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("リリース情報の解析に失敗しました: {e}"))?;

    let latest_tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if latest_tag.is_empty() {
        return Err("最新リリースのバージョン情報が見つかりません".into());
    }

    let notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let release_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let published_at = json
        .get("published_at")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // 添付アセットから MediaVault.exe (または任意の .exe) を探す
    let mut download_url = String::new();
    let mut asset_name = String::new();
    let mut asset_size: u64 = 0;

    if let Some(assets) = json.get("assets").and_then(|v| v.as_array()) {
        // まず名前に mediavault を含む .exe を優先
        let preferred = assets
            .iter()
            .find(|a| {
                a.get("name")
                    .and_then(|n| n.as_str())
                    .map(|n| {
                        let low = n.to_ascii_lowercase();
                        low.ends_with(".exe") && low.contains("mediavault")
                    })
                    .unwrap_or(false)
            })
            .or_else(|| {
                assets.iter().find(|a| {
                    a.get("name")
                        .and_then(|n| n.as_str())
                        .map(|n| n.to_ascii_lowercase().ends_with(".exe"))
                        .unwrap_or(false)
                })
            });

        if let Some(asset) = preferred {
            asset_name = asset
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            asset_size = asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            // プライベートリポジトリでも動くように、トークンがある場合は API asset URL も利用可能
            let has_token = config
                .github_token
                .as_deref()
                .map(|t| !t.trim().is_empty())
                .unwrap_or(false);
            download_url = if has_token {
                asset
                    .get("url")
                    .and_then(|v| v.as_str())
                    .or_else(|| asset.get("browser_download_url").and_then(|v| v.as_str()))
                    .unwrap_or("")
                    .to_string()
            } else {
                asset
                    .get("browser_download_url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };
        }
    }

    let update_available = is_newer_version(&latest_tag, CURRENT_VERSION);

    Ok(UpdateCheckResult {
        current_version: CURRENT_VERSION.to_string(),
        latest_version: latest_tag,
        update_available,
        release_notes: notes,
        release_url,
        published_at,
        download_url,
        asset_name,
        asset_size,
    })
}

/// ダウンロードしたファイルが有効な Windows 実行ファイル (PE: "MZ") か検証
fn validate_windows_exe(path: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("ファイル確認失敗: {e}"))?;
    if meta.len() < 512 * 1024 {
        return Err("ダウンロードされた EXE ファイルのサイズが小さすぎます（破損またはエラー応答の可能性）".into());
    }
    let mut f = File::open(path).map_err(|e| format!("ファイル読込失敗: {e}"))?;
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic)
        .map_err(|e| format!("ヘッダー読込失敗: {e}"))?;
    if &magic != b"MZ" {
        return Err("有効な Windows 実行ファイル (EXE) ではありません".into());
    }
    Ok(())
}

/// 新 EXE をダウンロードし、実行中の EXE を .old へリネームして差し替え・再起動する
pub fn download_and_replace_exe(
    download_url: &str,
    github_token: Option<&str>,
) -> Result<(), String> {
    if download_url.trim().is_empty() {
        return Err("ダウンロード URL が見つかりません（Release に MediaVault.exe が添付されているか確認してください）".into());
    }

    let current_exe =
        std::env::current_exe().map_err(|e| format!("実行ファイルパス取得失敗: {e}"))?;
    let new_path = current_exe.with_extension("exe.new");
    let old_path = current_exe.with_extension("exe.old");

    let _ = std::fs::remove_file(&new_path);

    let mut cmd = hidden_command("curl.exe");
    cmd.args([
        "-fsSL",
        "--max-time",
        "300",
        "-H",
        "User-Agent: MediaVault-Updater",
    ]);

    if let Some(token) = github_token {
        let t = token.trim();
        if !t.is_empty() {
            cmd.args([
                "-H",
                &format!("Authorization: Bearer {t}"),
                "-H",
                "Accept: application/octet-stream",
            ]);
        }
    }

    cmd.arg("-o").arg(&new_path).arg(download_url);

    let output = cmd
        .output()
        .map_err(|e| format!("ダウンロード起動失敗: {e}"))?;

    if !output.status.success() {
        let _ = std::fs::remove_file(&new_path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("EXE のダウンロードに失敗しました: {}", stderr.trim()));
    }

    if let Err(err) = validate_windows_exe(&new_path) {
        let _ = std::fs::remove_file(&new_path);
        return Err(err);
    }

    // 既存の .old が残っていれば消す
    if old_path.exists() {
        let _ = std::fs::remove_file(&old_path);
    }

    // Windows では実行中の EXE でもリネームは可能
    std::fs::rename(&current_exe, &old_path)
        .map_err(|e| format!("現在の EXE の退避に失敗しました: {e}"))?;

    if let Err(e) = std::fs::rename(&new_path, &current_exe) {
        // 失敗時はロールバック
        let _ = std::fs::rename(&old_path, &current_exe);
        return Err(format!("新しい EXE の配置に失敗しました: {e}"));
    }

    // 新しい EXE を起動
    Command::new(&current_exe)
        .spawn()
        .map_err(|e| format!("新しい EXE の起動に失敗しました: {e}"))?;

    Ok(())
}
