use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{FolderItem, PlayerSizeConfig, TagItem, UpdateConfig, VideoItem, VideoQuery};

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(db_path: &Path) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("DBディレクトリ作成失敗: {e}"))?;
        }
        let conn = Connection::open(db_path).map_err(|e| format!("SQLite接続失敗: {e}"))?;

        // 高速化チューニング (WAL + メモリキャッシュ64MB + ロック待機5秒)
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA cache_size = -64000;
            PRAGMA temp_store = MEMORY;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;
            ",
        )
        .map_err(|e| format!("PRAGMA設定失敗: {e}"))?;

        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS folders (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL UNIQUE,
                added_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
            );

            CREATE TABLE IF NOT EXISTS videos (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL UNIQUE,
                filename TEXT NOT NULL,
                folder_path TEXT NOT NULL,
                size INTEGER NOT NULL DEFAULT 0,
                mtime INTEGER NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                width INTEGER NOT NULL DEFAULT 0,
                height INTEGER NOT NULL DEFAULT 0,
                codec TEXT NOT NULL DEFAULT '',
                bitrate INTEGER NOT NULL DEFAULT 0,
                thumb_ready INTEGER NOT NULL DEFAULT 0,
                phash TEXT,
                phash_status INTEGER NOT NULL DEFAULT 0,
                play_count INTEGER NOT NULL DEFAULT 0,
                last_played_at INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
            );

            CREATE INDEX IF NOT EXISTS idx_videos_folder ON videos(folder_path);
            CREATE INDEX IF NOT EXISTS idx_videos_mtime ON videos(mtime DESC);
            CREATE INDEX IF NOT EXISTS idx_videos_duration ON videos(duration_ms);
            CREATE INDEX IF NOT EXISTS idx_videos_phash_status ON videos(phash_status);

            CREATE TABLE IF NOT EXISTS tags (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                color TEXT NOT NULL DEFAULT '#3b82f6'
            );

            CREATE TABLE IF NOT EXISTS video_tags (
                video_id INTEGER NOT NULL,
                tag_id INTEGER NOT NULL,
                PRIMARY KEY (video_id, tag_id),
                FOREIGN KEY (video_id) REFERENCES videos(id) ON DELETE CASCADE,
                FOREIGN KEY (tag_id) REFERENCES tags(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_video_tags_tag ON video_tags(tag_id);

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )
        .map_err(|e| format!("テーブル初期化失敗: {e}"))?;

        // 既存 DB 向けマイグレーション（カラムが未存在の場合のみ追加）
        let _ = conn.execute(
            "ALTER TABLE videos ADD COLUMN play_count INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE videos ADD COLUMN last_played_at INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE videos ADD COLUMN color_hist TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE videos ADD COLUMN content_hash TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE videos ADD COLUMN thumb_color REAL",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_videos_play_count ON videos(play_count DESC)",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_videos_content_hash ON videos(content_hash)",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_videos_thumb_color ON videos(thumb_color)",
            [],
        );

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn add_folder(&self, path: &str) -> Result<FolderItem, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR IGNORE INTO folders (path) VALUES (?1)",
            params![path],
        )
        .map_err(|e| e.to_string())?;

        let (id, video_count): (i64, i64) = conn
            .query_row(
                "SELECT f.id, (SELECT COUNT(*) FROM videos v WHERE v.folder_path = f.path)
                 FROM folders f WHERE f.path = ?1",
                params![path],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|e| e.to_string())?;

        Ok(FolderItem {
            id,
            path: path.to_string(),
            video_count,
        })
    }

    pub fn remove_folder(&self, folder_id: i64, remove_videos: bool) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let folder_path: Option<String> = conn
            .query_row(
                "SELECT path FROM folders WHERE id = ?1",
                params![folder_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        if let Some(path) = folder_path {
            if remove_videos {
                conn.execute("DELETE FROM videos WHERE folder_path = ?1", params![path])
                    .map_err(|e| e.to_string())?;
            }
            conn.execute("DELETE FROM folders WHERE id = ?1", params![folder_id])
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn list_folders(&self) -> Result<Vec<FolderItem>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT f.id, f.path, (SELECT COUNT(*) FROM videos v WHERE v.folder_path = f.path)
                 FROM folders f ORDER BY f.added_at DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok(FolderItem {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    video_count: row.get(2)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut result = Vec::new();
        for r in rows {
            result.push(r.map_err(|e| e.to_string())?);
        }
        Ok(result)
    }

    /// 既存ファイル一覧を (path -> (id, size, mtime, thumb_ready, phash_status, content_hash)) で取得
    pub fn get_existing_files_map(
        &self,
        folder_path: &str,
    ) -> Result<HashMap<String, (i64, i64, i64, bool, i32, Option<String>)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, path, size, mtime, thumb_ready, phash_status, content_hash
                 FROM videos WHERE folder_path = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![folder_path], |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    (
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i32>(4)? != 0,
                        row.get::<_, i32>(5)?,
                        row.get::<_, Option<String>>(6)?,
                    ),
                ))
            })
            .map_err(|e| e.to_string())?;

        let mut map = HashMap::new();
        for r in rows {
            let (k, v) = r.map_err(|e| e.to_string())?;
            map.insert(k, v);
        }
        Ok(map)
    }

    pub fn set_video_content_hash(&self, id: i64, content_hash: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE videos SET content_hash = ?2 WHERE id = ?1",
            params![id, content_hash],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_video_content_hash(&self, id: i64) -> Result<Option<String>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT content_hash FROM videos WHERE id = ?1",
            params![id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .map(|o| o.flatten())
        .map_err(|e| e.to_string())
    }

    /// 同じ content_hash を持ち、元のパスがディスク上から消えている動画レコードを探す（移動・リネーム検知）
    pub fn find_moved_video_by_hash(
        &self,
        content_hash: &str,
    ) -> Result<Option<(i64, String, bool, i32)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, path, thumb_ready, phash_status
                 FROM videos WHERE content_hash = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![content_hash], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i32>(2)? != 0,
                    r.get::<_, i32>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;

        for r in rows {
            let (id, old_path, thumb_ready, phash_status) = r.map_err(|e| e.to_string())?;
            if !Path::new(&old_path).exists() {
                return Ok(Some((id, old_path, thumb_ready, phash_status)));
            }
        }
        Ok(None)
    }

    /// 移動・リネームされた動画のパス情報だけを更新し、ID・サムネ・タグ・再生回数・指紋を全引き継ぎ
    pub fn relocate_video(
        &self,
        id: i64,
        new_path: &str,
        new_filename: &str,
        new_folder_path: &str,
        size: i64,
        mtime: i64,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE videos SET
               path = ?2,
               filename = ?3,
               folder_path = ?4,
               size = ?5,
               mtime = ?6
             WHERE id = ?1",
            params![id, new_path, new_filename, new_folder_path, size, mtime],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 動画の基本情報を一括 Upsert して ID を返す
    pub fn upsert_video_basic(
        &self,
        path: &str,
        filename: &str,
        folder_path: &str,
        size: i64,
        mtime: i64,
    ) -> Result<i64, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO videos (path, filename, folder_path, size, mtime)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(path) DO UPDATE SET
               filename = excluded.filename,
               folder_path = excluded.folder_path,
               size = excluded.size,
               mtime = excluded.mtime,
               thumb_ready = CASE WHEN videos.size != excluded.size OR videos.mtime != excluded.mtime THEN 0 ELSE videos.thumb_ready END,
               phash_status = CASE WHEN videos.size != excluded.size OR videos.mtime != excluded.mtime THEN 0 ELSE videos.phash_status END",
            params![path, filename, folder_path, size, mtime],
        )
        .map_err(|e| e.to_string())?;

        conn.query_row("SELECT id FROM videos WHERE path = ?1", params![path], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())
    }

    /// メタデータ・サムネイルのみ高速更新（通常スキャン用）
    /// thumb_state: 0=未処理, 1=生成完了, 2=生成失敗
    pub fn update_video_basic_analysis(
        &self,
        id: i64,
        duration_ms: i64,
        width: i32,
        height: i32,
        codec: &str,
        bitrate: i64,
        thumb_state: i32,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE videos SET
               duration_ms = ?2,
               width = ?3,
               height = ?4,
               codec = ?5,
               bitrate = ?6,
               thumb_ready = ?7
             WHERE id = ?1",
            params![id, duration_ms, width, height, codec, bitrate, thumb_state],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 重複解析が未完了（phash_status != 3）の動画一覧を取得
    pub fn list_videos_needing_duplicate_analysis(&self) -> Result<Vec<(i64, String, i64)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, path, duration_ms FROM videos
                 WHERE phash_status != 3
                 ORDER BY id ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    /// 5枚サムネイル一括生成用に全動画の (id, path, folder_path, duration_ms) を取得
    pub fn list_videos_for_multi_thumbs(&self) -> Result<Vec<(i64, String, String, i64)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, path, folder_path, duration_ms FROM videos ORDER BY mtime DESC, id DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    /// 重複チェック用データ（16点フレーム＋色彩ヒストグラム）のみ更新
    pub fn update_video_duplicate_data(
        &self,
        id: i64,
        phash: Option<&str>,
        color_hist: Option<&str>,
        phash_status: i32,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE videos SET
               phash = COALESCE(?2, phash),
               color_hist = COALESCE(?3, color_hist),
               phash_status = ?4
             WHERE id = ?1",
            params![id, phash, color_hist, phash_status],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_videos_by_ids(&self, ids: &[i64]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare("DELETE FROM videos WHERE id = ?1")
                .map_err(|e| e.to_string())?;
            for id in ids {
                stmt.execute(params![id]).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_video_by_id(&self, id: i64) -> Result<Option<VideoItem>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut item = match conn
            .query_row(
                "SELECT id, path, filename, folder_path, size, mtime, duration_ms, width, height, codec, bitrate, thumb_ready, phash_status, play_count, last_played_at, created_at
                 FROM videos WHERE id = ?1",
                params![id],
                |row| {
                    Ok(VideoItem {
                        id: row.get(0)?,
                        path: row.get(1)?,
                        filename: row.get(2)?,
                        folder_path: row.get(3)?,
                        size: row.get(4)?,
                        mtime: row.get(5)?,
                        duration_ms: row.get(6)?,
                        width: row.get(7)?,
                        height: row.get(8)?,
                        codec: row.get(9)?,
                        bitrate: row.get(10)?,
                        thumb_ready: row.get::<_, i32>(11)? == 1,
                        thumb_failed: row.get::<_, i32>(11)? == 2,
                        phash_ready: matches!(row.get::<_, i32>(12)?, 1 | 3),
                        play_count: row.get(13)?,
                        last_played_at: row.get(14)?,
                        tags: Vec::new(),
                        created_at: row.get(15)?,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())?
        {
            Some(v) => v,
            None => return Ok(None),
        };

        let mut stmt = conn
            .prepare("SELECT tag_id FROM video_tags WHERE video_id = ?1")
            .map_err(|e| e.to_string())?;
        let tag_rows = stmt
            .query_map(params![id], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        for t in tag_rows {
            item.tags.push(t.map_err(|e| e.to_string())?);
        }
        Ok(Some(item))
    }

    pub fn get_video_path(&self, id: i64) -> Result<Option<String>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row("SELECT path FROM videos WHERE id = ?1", params![id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn get_video_path_and_duration(&self, id: i64) -> Result<Option<(String, i64)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT path, duration_ms FROM videos WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn mark_thumb_ready(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE videos SET thumb_ready = 1 WHERE id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn increment_play_count(&self, id: i64) -> Result<i64, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE videos SET play_count = play_count + 1, last_played_at = strftime('%s','now') WHERE id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT play_count FROM videos WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
    }

    pub fn reset_play_count(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE videos SET play_count = 0, last_played_at = 0 WHERE id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// インポート照合用に全動画の (id, path, filename, size, play_count) を取得
    pub fn list_videos_for_matching(&self) -> Result<Vec<(i64, String, String, i64, i64)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, path, filename, size, play_count FROM videos")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    /// タグ名から既存タグを取得、なければ新規作成して (id, created_new) を返す
    pub fn get_or_create_tag(&self, name: &str, color: &str) -> Result<(i64, bool), String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("空のタグ名です".into());
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        if let Some(existing_id) = conn
            .query_row(
                "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE",
                params![trimmed],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
        {
            return Ok((existing_id, false));
        }

        conn.execute(
            "INSERT INTO tags (name, color) VALUES (?1, ?2)",
            params![trimmed, color],
        )
        .map_err(|e| e.to_string())?;
        Ok((conn.last_insert_rowid(), true))
    }

    /// 動画とタグのペアを一括登録し、新規追加された件数を返す
    pub fn bulk_insert_video_tags(&self, pairs: &[(i64, i64)]) -> Result<usize, String> {
        if pairs.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut added = 0usize;
        {
            let mut stmt = tx
                .prepare("INSERT OR IGNORE INTO video_tags (video_id, tag_id) VALUES (?1, ?2)")
                .map_err(|e| e.to_string())?;
            for &(vid, tid) in pairs {
                let changed = stmt.execute(params![vid, tid]).map_err(|e| e.to_string())?;
                added += changed;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(added)
    }

    /// 再生回数をインポート（既存値より大きい場合のみ更新）
    pub fn bulk_merge_play_counts(&self, updates: &[(i64, i64, i64)]) -> Result<usize, String> {
        if updates.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut updated = 0usize;
        {
            let mut stmt = tx
                .prepare(
                    "UPDATE videos
                     SET play_count = MAX(play_count, ?2),
                         last_played_at = MAX(last_played_at, ?3)
                     WHERE id = ?1 AND play_count < ?2",
                )
                .map_err(|e| e.to_string())?;
            for &(vid, count, last_access) in updates {
                let changed = stmt
                    .execute(params![vid, count, last_access])
                    .map_err(|e| e.to_string())?;
                updated += changed;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(updated)
    }

    /// 孤立キャッシュ判定用に、DB に現存する全動画 ID と content_hash を取得
    pub fn get_valid_cache_keys(
        &self,
    ) -> Result<(std::collections::HashSet<i64>, std::collections::HashSet<String>), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, content_hash FROM videos")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)))
            .map_err(|e| e.to_string())?;

        let mut ids = std::collections::HashSet::new();
        let mut hashes = std::collections::HashSet::new();
        for r in rows {
            let (id, h) = r.map_err(|e| e.to_string())?;
            ids.insert(id);
            if let Some(hs) = h {
                if !hs.is_empty() {
                    hashes.insert(hs);
                }
            }
        }
        Ok((ids, hashes))
    }

    /// タグ自動提案用に全動画の軽量スナップショット (id, path, filename, color_hist, tag_ids) を取得
    pub fn list_videos_for_tag_suggest(
        &self,
    ) -> Result<Vec<(i64, String, String, String, Vec<i64>)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut tag_map: HashMap<i64, Vec<i64>> = HashMap::new();
        {
            let mut stmt = conn
                .prepare("SELECT video_id, tag_id FROM video_tags")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
                .map_err(|e| e.to_string())?;
            for r in rows {
                let (vid, tid) = r.map_err(|e| e.to_string())?;
                tag_map.entry(vid).or_default().push(tid);
            }
        }

        let mut stmt = conn
            .prepare("SELECT id, path, filename, COALESCE(color_hist, '') FROM videos")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;

        let mut out = Vec::new();
        for r in rows {
            let (id, path, filename, hist) = r.map_err(|e| e.to_string())?;
            let tags = tag_map.remove(&id).unwrap_or_default();
            out.push((id, path, filename, hist, tags));
        }
        Ok(out)
    }

    /// 高速フィルタ＋ソート付き動画一覧取得
    pub fn query_videos(&self, query: &VideoQuery) -> Result<Vec<VideoItem>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;

        // 全 video_tags を一括ロード（数万件でも数ミリ秒）
        let mut tag_map: HashMap<i64, Vec<i64>> = HashMap::new();
        {
            let mut stmt = conn
                .prepare("SELECT video_id, tag_id FROM video_tags")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
                .map_err(|e| e.to_string())?;
            for r in rows {
                let (vid, tid) = r.map_err(|e| e.to_string())?;
                tag_map.entry(vid).or_default().push(tid);
            }
        }

        let order_col = match query.sort_by.as_deref() {
            Some("name") => "filename COLLATE NOCASE",
            Some("size") => "size",
            Some("duration") => "duration_ms",
            Some("resolution") => "(width * height)",
            Some("play_count") => "play_count",
            Some("last_played") => "last_played_at",
            Some("created") => "created_at",
            Some("color") => "COALESCE(thumb_color, 999999.0)",
            _ => "mtime",
        };
        let order_dir = match query.sort_dir.as_deref() {
            Some("asc") => "ASC",
            _ => "DESC",
        };

        let sql = format!(
            "SELECT id, path, filename, folder_path, size, mtime, duration_ms, width, height, codec, bitrate, thumb_ready, phash_status, play_count, last_played_at, created_at
             FROM videos ORDER BY {order_col} {order_dir}, id DESC"
        );

        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok(VideoItem {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    filename: row.get(2)?,
                    folder_path: row.get(3)?,
                    size: row.get(4)?,
                    mtime: row.get(5)?,
                    duration_ms: row.get(6)?,
                    width: row.get(7)?,
                    height: row.get(8)?,
                    codec: row.get(9)?,
                    bitrate: row.get(10)?,
                    thumb_ready: row.get::<_, i32>(11)? == 1,
                    thumb_failed: row.get::<_, i32>(11)? == 2,
                    phash_ready: matches!(row.get::<_, i32>(12)?, 1 | 3),
                    play_count: row.get(13)?,
                    last_played_at: row.get(14)?,
                    tags: Vec::new(),
                    created_at: row.get(15)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let search_lower = query
            .search
            .as_ref()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());
        let filter_tags = query.tag_ids.as_ref().filter(|v| !v.is_empty());
        let is_or_mode = query.tag_mode.as_deref() == Some("or");
        let untagged_only = query.untagged_only.unwrap_or(false);
        let folder_filter = query.folder_path.as_deref().filter(|s| !s.is_empty());
        let folders_filter = query.folder_paths.as_ref().filter(|v| !v.is_empty());

        let mut result = Vec::new();
        for r in rows {
            let mut item = r.map_err(|e| e.to_string())?;
            if let Some(tags) = tag_map.remove(&item.id) {
                item.tags = tags;
            }

            if let Some(fps) = folders_filter {
                if !fps.iter().any(|fp| fp == &item.folder_path) {
                    continue;
                }
            } else if let Some(fp) = folder_filter {
                if item.folder_path != fp {
                    continue;
                }
            }
            if untagged_only && !item.tags.is_empty() {
                continue;
            }
            if let Some(ftags) = filter_tags {
                let matched = if is_or_mode {
                    ftags.iter().any(|t| item.tags.contains(t))
                } else {
                    ftags.iter().all(|t| item.tags.contains(t))
                };
                if !matched {
                    continue;
                }
            }
            if let Some(ref q) = search_lower {
                if !item.filename.to_lowercase().contains(q)
                    && !item.path.to_lowercase().contains(q)
                {
                    continue;
                }
            }
            result.push(item);
        }

        Ok(result)
    }

    // --- タグ操作 ---

    pub fn list_tags(&self) -> Result<Vec<TagItem>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT t.id, t.name, t.color, COUNT(vt.video_id) as cnt
                 FROM tags t
                 LEFT JOIN video_tags vt ON t.id = vt.tag_id
                 GROUP BY t.id
                 ORDER BY cnt DESC, t.name COLLATE NOCASE ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(TagItem {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    color: r.get(2)?,
                    count: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn create_tag(&self, name: &str, color: &str) -> Result<TagItem, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("タグ名を入力してください".into());
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO tags (name, color) VALUES (?1, ?2)",
            params![trimmed, color],
        )
        .map_err(|e| format!("タグ作成失敗（同名のタグが既に存在する可能性があります）: {e}"))?;
        let id = conn.last_insert_rowid();
        Ok(TagItem {
            id,
            name: trimmed.to_string(),
            color: color.to_string(),
            count: 0,
        })
    }

    pub fn update_tag(&self, id: i64, name: &str, color: &str) -> Result<(), String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("タグ名を入力してください".into());
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE tags SET name = ?2, color = ?3 WHERE id = ?1",
            params![id, trimmed, color],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_tag(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM tags WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn assign_tags_to_videos(
        &self,
        video_ids: &[i64],
        tag_ids: &[i64],
    ) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare("INSERT OR IGNORE INTO video_tags (video_id, tag_id) VALUES (?1, ?2)")
                .map_err(|e| e.to_string())?;
            for &vid in video_ids {
                for &tid in tag_ids {
                    stmt.execute(params![vid, tid]).map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn remove_tags_from_videos(
        &self,
        video_ids: &[i64],
        tag_ids: &[i64],
    ) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare("DELETE FROM video_tags WHERE video_id = ?1 AND tag_id = ?2")
                .map_err(|e| e.to_string())?;
            for &vid in video_ids {
                for &tid in tag_ids {
                    stmt.execute(params![vid, tid]).map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 重複削除時に削除される動画のタグを残す動画へ引き継ぐ
    pub fn transfer_tags(&self, from_video_ids: &[i64], to_video_id: i64) -> Result<(), String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT OR IGNORE INTO video_tags (video_id, tag_id)
                     SELECT ?1, tag_id FROM video_tags WHERE video_id = ?2",
                )
                .map_err(|e| e.to_string())?;
            for &from_id in from_video_ids {
                if from_id != to_video_id {
                    stmt.execute(params![to_video_id, from_id])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 重複検出用に pHash + カラーヒストグラム計算済みの全動画を取得
    pub fn get_all_videos_with_fingerprints(&self) -> Result<Vec<(VideoItem, String, String)>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;

        let mut tag_map: HashMap<i64, Vec<i64>> = HashMap::new();
        {
            let mut stmt = conn
                .prepare("SELECT video_id, tag_id FROM video_tags")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
                .map_err(|e| e.to_string())?;
            for r in rows {
                let (vid, tid) = r.map_err(|e| e.to_string())?;
                tag_map.entry(vid).or_default().push(tid);
            }
        }

        let mut stmt = conn
            .prepare(
                "SELECT id, path, filename, folder_path, size, mtime, duration_ms, width, height, codec, bitrate, thumb_ready, phash_status, play_count, last_played_at, created_at, phash, COALESCE(color_hist, '')
                 FROM videos
                 WHERE phash IS NOT NULL AND phash != '' AND phash_status IN (1, 3)
                 ORDER BY duration_ms ASC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map([], |row| {
                Ok((
                    VideoItem {
                        id: row.get(0)?,
                        path: row.get(1)?,
                        filename: row.get(2)?,
                        folder_path: row.get(3)?,
                        size: row.get(4)?,
                        mtime: row.get(5)?,
                        duration_ms: row.get(6)?,
                        width: row.get(7)?,
                        height: row.get(8)?,
                        codec: row.get(9)?,
                        bitrate: row.get(10)?,
                        thumb_ready: row.get::<_, i32>(11)? == 1,
                        thumb_failed: row.get::<_, i32>(11)? == 2,
                        phash_ready: matches!(row.get::<_, i32>(12)?, 1 | 3),
                        play_count: row.get(13)?,
                        last_played_at: row.get(14)?,
                        tags: Vec::new(),
                        created_at: row.get(15)?,
                    },
                    row.get::<_, String>(16)?,
                    row.get::<_, String>(17)?,
                ))
            })
            .map_err(|e| e.to_string())?;

        let mut out = Vec::new();
        for r in rows {
            let (mut v, ph, ch) = r.map_err(|e| e.to_string())?;
            if let Some(tags) = tag_map.remove(&v.id) {
                v.tags = tags;
            }
            out.push((v, ph, ch));
        }
        Ok(out)
    }

    pub fn get_stats(&self) -> Result<(i64, i64, i64, i64, i64), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let (total_videos, total_size, phash_ready, thumb_ready): (i64, i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(size), 0),
                        COALESCE(SUM(CASE WHEN phash_status = 3 THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN thumb_ready = 1 THEN 1 ELSE 0 END), 0)
                 FROM videos",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .map_err(|e| e.to_string())?;

        let total_tags: i64 = conn
            .query_row("SELECT COUNT(*) FROM tags", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;

        Ok((total_videos, total_size, total_tags, phash_ready, thumb_ready))
    }

    pub fn get_player_size(&self) -> PlayerSizeConfig {
        let conn = match self.conn.lock() {
            Ok(c) => c,
            Err(_) => {
                return PlayerSizeConfig {
                    width: 960,
                    height: 540,
                    always_on_top: false,
                }
            }
        };
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'player_size'",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();

        raw.and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(PlayerSizeConfig {
                width: 960,
                height: 540,
                always_on_top: false,
            })
    }

    pub fn save_player_size(&self, cfg: &PlayerSizeConfig) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let json = serde_json::to_string(cfg).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('player_size', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_update_config(&self) -> UpdateConfig {
        let default_cfg = || UpdateConfig {
            github_repo: "ubel600/media-vault".to_string(),
            github_token: None,
            auto_check: true,
        };
        let conn = match self.conn.lock() {
            Ok(c) => c,
            Err(_) => return default_cfg(),
        };
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'update_config'",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();

        raw.and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(default_cfg)
    }

    pub fn save_update_config(&self, cfg: &UpdateConfig) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let json = serde_json::to_string(cfg).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('update_config', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// サムネイル色彩ソートキーが未計算の動画 ID 一覧を取得
    pub fn list_videos_missing_thumb_color(&self) -> Result<Vec<i64>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id FROM videos WHERE thumb_ready = 1 AND thumb_color IS NULL ORDER BY id ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows.flatten() {
            out.push(r);
        }
        Ok(out)
    }

    /// サムネイル色彩ソートキーを一括保存
    pub fn update_thumb_colors(&self, items: &[(i64, f64)]) -> Result<(), String> {
        if items.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare("UPDATE videos SET thumb_color = ?2 WHERE id = ?1")
                .map_err(|e| e.to_string())?;
            for &(id, color_key) in items {
                let _ = stmt.execute(params![id, color_key]);
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 指定動画の色彩キャッシュをリセット（サムネ差し替え・再生成時用）
    pub fn clear_thumb_color(&self, video_id: i64) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE videos SET thumb_color = NULL WHERE id = ?1",
            params![video_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}
