use serde::{Deserialize, Serialize};

/// 動画一覧・詳細で扱う動画メタデータ
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoItem {
    pub id: i64,
    pub path: String,
    pub filename: String,
    pub folder_path: String,
    pub size: i64,
    pub mtime: i64,
    pub duration_ms: i64,
    pub width: i32,
    pub height: i32,
    pub codec: String,
    pub bitrate: i64,
    pub thumb_ready: bool,
    pub thumb_failed: bool,
    pub phash_ready: bool,
    pub play_count: i64,
    pub last_played_at: i64,
    pub tags: Vec<i64>,
    pub created_at: i64,
}

/// タグ情報
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagItem {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub count: i64,
}

/// 登録済み監視フォルダ
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderItem {
    pub id: i64,
    pub path: String,
    pub video_count: i64,
}

/// 重複グループ内の1動画情報
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateItem {
    pub video: VideoItem,
    pub distance_to_best: u32,
    pub similarity_percent: f32,
    pub frame_score: f32,
    pub color_score: f32,
    pub sequence_score: f32,
}

/// 重複検出オプション（3方式の有効化と一致率閾値）
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateSearchOptions {
    pub min_similarity: Option<f32>,
    pub use_frame_match: Option<bool>,
    pub use_color_hist: Option<bool>,
    pub use_sequence_match: Option<bool>,
}

/// 重複検出グループ
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub group_id: usize,
    pub items: Vec<DuplicateItem>,
    pub total_reclaimable_bytes: i64,
}

/// スキャン進捗イベントペイロード
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub phase: String,
    pub current: usize,
    pub total: usize,
    pub message: String,
    pub done: bool,
}

/// 動画一覧取得フィルタ
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoQuery {
    pub search: Option<String>,
    pub tag_ids: Option<Vec<i64>>,
    pub tag_mode: Option<String>, // "and" | "or"
    pub untagged_only: Option<bool>,
    pub folder_path: Option<String>,
    pub folder_paths: Option<Vec<String>>,
    pub sort_by: Option<String>,  // "mtime" | "name" | "size" | "duration" | "resolution" | "created"
    pub sort_dir: Option<String>, // "asc" | "desc"
}

/// プレイヤーウィンドウの固定サイズ設定
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSizeConfig {
    pub width: u32,
    pub height: u32,
    pub always_on_top: bool,
}

/// プレイヤーへ送る再生指示ペイロード
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayVideoPayload {
    pub video: VideoItem,
    pub playback_url: String,
    pub needs_transcode: bool,
    pub playlist_ids: Vec<i64>,
    pub start_seconds: Option<f64>,
}

/// アプリ全体の統計情報
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStats {
    pub total_videos: i64,
    pub total_size: i64,
    pub total_tags: i64,
    pub phash_ready_count: i64,
    pub thumb_ready_count: i64,
    pub ffmpeg_available: bool,
}

/// オンラインアップデート設定
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateConfig {
    pub github_repo: String,
    pub github_token: Option<String>,
    pub auto_check: bool,
}

/// アップデート確認結果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_notes: String,
    pub release_url: String,
    pub published_at: String,
    pub download_url: String,
    pub asset_name: String,
    pub asset_size: u64,
}

/// SceneExplorer の自動検出パス
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneExplorerPaths {
    pub db_path: String,
    pub scexd_path: String,
}

/// SceneExplorer インポート結果サマリー
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneExplorerImportResult {
    pub se_files_count: usize,
    pub se_tagged_links_count: usize,
    pub tags_found: usize,
    pub tags_created: usize,
    pub matched_videos: usize,
    pub tag_links_added: usize,
    pub play_counts_updated: usize,
    pub unmatched_videos: usize,
}

/// キャッシュ使用状況
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    pub total_thumb_files: usize,
    pub total_thumb_bytes: u64,
    pub orphan_thumb_files: usize,
    pub orphan_thumb_bytes: u64,
    pub transcoded_files: usize,
    pub transcoded_bytes: u64,
}

/// キャッシュ削除結果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheCleanupResult {
    pub deleted_files: usize,
    pub freed_bytes: u64,
}

/// タグ自動提案の1候補
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagSuggestion {
    pub tag_id: i64,
    pub name: String,
    pub color: String,
    pub score: f32,
    pub reason: String,
}
