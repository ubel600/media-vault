use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::db::Database;
use crate::models::{SceneExplorerImportResult, SceneExplorerPaths};

const TAG_PALETTE: &[&str] = &[
    "#3b82f6", "#8b5cf6", "#ec4899", "#ef4444", "#f97316", "#eab308", "#22c55e", "#14b8a6",
    "#06b6d4", "#64748b",
];

fn normalize_path_key(p: &str) -> String {
    let mut s = p.trim().replace('/', "\\").to_lowercase();
    while s.contains("\\\\") {
        s = s.replace("\\\\", "\\");
    }
    s
}

fn join_dir_and_name(dir: &str, name: &str) -> String {
    let d = dir.trim_end_matches(['\\', '/']);
    let n = name.trim_start_matches(['\\', '/']);
    if d.is_empty() {
        n.to_string()
    } else {
        format!("{d}\\{n}")
    }
}

/// Windows 標準の SceneExplorer データ保存場所から db.sqlite3 と *.scexd を自動検出
pub fn detect_default_paths() -> SceneExplorerPaths {
    let mut db_path = String::new();
    let mut scexd_path = String::new();

    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let candidate = PathBuf::from(&local)
            .join("Ambiesoft")
            .join("SceneExplorer")
            .join("db.sqlite3");
        if candidate.exists() {
            db_path = candidate.to_string_lossy().to_string();
        }
    }

    if let Ok(profile) = std::env::var("USERPROFILE") {
        let doc_dir = PathBuf::from(&profile).join("Documents").join("SceneExplorer");
        let default_doc = doc_dir.join("default.scexd");
        if default_doc.exists() {
            scexd_path = default_doc.to_string_lossy().to_string();
        } else if let Ok(entries) = std::fs::read_dir(&doc_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("scexd"))
                    .unwrap_or(false)
                {
                    scexd_path = p.to_string_lossy().to_string();
                    break;
                }
            }
        }
    }

    SceneExplorerPaths {
        db_path,
        scexd_path,
    }
}

/// SceneExplorer の db.sqlite3 + *.scexd からタグ・紐付け・再生回数を安全に読み取り専用インポート
pub fn import_from_scene_explorer(
    db: &Database,
    se_db_path: &str,
    se_scexd_path: &str,
    import_play_counts: bool,
) -> Result<SceneExplorerImportResult, String> {
    let db_p = Path::new(se_db_path.trim());
    let doc_p = Path::new(se_scexd_path.trim());

    if !db_p.exists() {
        return Err("SceneExplorer の db.sqlite3 ファイルが見つかりません".into());
    }
    if !doc_p.exists() {
        return Err("SceneExplorer のドキュメントファイル (.scexd) が見つかりません".into());
    }

    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let se_db = Connection::open_with_flags(db_p, flags)
        .map_err(|e| format!("db.sqlite3 の読み込みに失敗しました: {e}"))?;
    let se_doc = Connection::open_with_flags(doc_p, flags)
        .map_err(|e| format!(".scexd ファイルの読み込みに失敗しました: {e}"))?;

    // 1. db.sqlite3 から DbInfo.dbid を取得
    let dbid_opt: Option<String> = se_db
        .query_row("SELECT dbid FROM DbInfo WHERE id = 1", [], |r| r.get(0))
        .or_else(|_| se_db.query_row("SELECT dbid FROM DbInfo LIMIT 1", [], |r| r.get(0)))
        .ok();

    // 2. db.sqlite3 から FileInfo を読み込み: se_file_id -> (full_path, name, size)
    let mut se_files: HashMap<i64, (String, String, i64)> = HashMap::new();
    {
        let mut stmt = se_db
            .prepare(
                "SELECT id, COALESCE(directory,''), COALESCE(name,''), COALESCE(size,0) FROM FileInfo",
            )
            .map_err(|e| format!("FileInfo テーブルの読み込みに失敗しました: {e}"))?;

        let rows = stmt
            .query_map([], |r| {
                let id: i64 = r.get(0)?;
                let dir: String = r.get(1)?;
                let name: String = r.get(2)?;
                let size: i64 = r.get(3)?;
                Ok((id, join_dir_and_name(&dir, &name), name, size))
            })
            .map_err(|e| format!("FileInfo クエリ失敗: {e}"))?;

        for row in rows.flatten() {
            se_files.insert(row.0, (row.1, row.2, row.3));
        }
    }

    // 3. .scexd から Tag テーブルを読み込み（まず dbid 一致を試し、0件なら dbid 制限を解除して全件読み込み）
    let mut all_tag_rows: Vec<(i64, String, String)> = Vec::new();
    {
        let mut stmt = se_doc
            .prepare("SELECT tagid, COALESCE(tag,''), COALESCE(dbid,'') FROM Tag")
            .map_err(|e| {
                format!(
                    "Tag テーブルの読み込みに失敗しました（正しい .scexd ファイルか確認してください）: {e}"
                )
            })?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| format!("Tag クエリ失敗: {e}"))?;
        for r in rows.flatten() {
            all_tag_rows.push(r);
        }
    }

    let use_dbid_filter = if let Some(ref target) = dbid_opt {
        all_tag_rows
            .iter()
            .any(|(_, _, d)| !d.is_empty() && d.eq_ignore_ascii_case(target))
    } else {
        false
    };

    let mut se_tags: HashMap<i64, String> = HashMap::new();
    for (tid, name, row_dbid) in &all_tag_rows {
        if use_dbid_filter {
            if let Some(ref target) = dbid_opt {
                if !row_dbid.is_empty() && !row_dbid.eq_ignore_ascii_case(target) {
                    continue;
                }
            }
        }
        let trimmed = name.trim().to_string();
        if !trimmed.is_empty() {
            se_tags.insert(*tid, trimmed);
        }
    }

    // 4. .scexd から Tagged テーブルを読み込み: se_file_id -> Vec<se_tag_id>
    let mut se_tagged: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut se_tagged_links_count = 0usize;
    {
        let mut stmt = se_doc
            .prepare("SELECT id, tagid, COALESCE(dbid,'') FROM Tagged")
            .map_err(|e| format!("Tagged テーブルの読み込みに失敗しました: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| format!("Tagged クエリ失敗: {e}"))?;

        for row in rows.flatten() {
            let (fid, tid, row_dbid) = row;
            if use_dbid_filter {
                if let Some(ref target) = dbid_opt {
                    if !row_dbid.is_empty() && !row_dbid.eq_ignore_ascii_case(target) {
                        continue;
                    }
                }
            }
            if se_tags.contains_key(&tid) {
                se_tagged.entry(fid).or_default().push(tid);
                se_tagged_links_count += 1;
            }
        }
    }

    // 5. .scexd から Access テーブル（再生回数 opencount / lastaccess）を読み込み
    let mut se_access: HashMap<i64, (i64, i64)> = HashMap::new();
    if import_play_counts {
        if let Ok(mut stmt) = se_doc.prepare(
            "SELECT id, COALESCE(opencount,0), COALESCE(lastaccess,0), COALESCE(dbid,'') FROM Access",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (fid, cnt, last, row_dbid) = row;
                    if use_dbid_filter {
                        if let Some(ref target) = dbid_opt {
                            if !row_dbid.is_empty() && !row_dbid.eq_ignore_ascii_case(target) {
                                continue;
                            }
                        }
                    }
                    if cnt > 0 {
                        se_access.insert(fid, (cnt, last));
                    }
                }
            }
        }
    }

    // 6. MediaVault 側のタグを作成・マッピング
    let mut se_to_mv_tag: HashMap<i64, i64> = HashMap::new();
    let mut tags_created = 0usize;
    let mut color_idx = 0usize;

    for (&se_tid, tag_name) in &se_tags {
        let color = TAG_PALETTE[color_idx % TAG_PALETTE.len()];
        color_idx += 1;
        if let Ok((mv_tid, created)) = db.get_or_create_tag(tag_name, color) {
            se_to_mv_tag.insert(se_tid, mv_tid);
            if created {
                tags_created += 1;
            }
        }
    }

    // 7. MediaVault 側の動画一覧を3段階照合用マップに変換
    //    優先1: 正規化フルパス一致
    //    優先2: (ファイル名小文字, サイズ) 一致
    //    優先3: ファイル名小文字のユニーク一致（同名ファイルが1件のみのとき）
    let mv_videos = db.list_videos_for_matching()?;
    let mut path_to_mv_id: HashMap<String, i64> = HashMap::with_capacity(mv_videos.len());
    let mut name_size_to_mv_id: HashMap<(String, i64), i64> =
        HashMap::with_capacity(mv_videos.len());
    let mut name_counts: HashMap<String, usize> = HashMap::with_capacity(mv_videos.len());
    let mut name_to_mv_id: HashMap<String, i64> = HashMap::with_capacity(mv_videos.len());

    for (mv_id, mv_path, mv_filename, mv_size, _play_count) in mv_videos {
        path_to_mv_id.insert(normalize_path_key(&mv_path), mv_id);
        let lower_name = mv_filename.to_lowercase();
        if mv_size > 0 {
            name_size_to_mv_id.insert((lower_name.clone(), mv_size), mv_id);
        }
        *name_counts.entry(lower_name.clone()).or_insert(0) += 1;
        name_to_mv_id.insert(lower_name, mv_id);
    }

    let mut pairs_to_insert: Vec<(i64, i64)> = Vec::new();
    let mut play_count_updates: Vec<(i64, i64, i64)> = Vec::new();
    let mut matched_mv_ids: HashSet<i64> = HashSet::new();
    let mut unmatched_videos = 0usize;

    for (se_fid, (se_path, se_name, se_size)) in &se_files {
        let has_tags = se_tagged.contains_key(se_fid);
        let access_info = se_access.get(se_fid).copied();
        if !has_tags && access_info.is_none() {
            continue;
        }

        let lower_name = se_name.to_lowercase();
        let mv_id_opt = path_to_mv_id
            .get(&normalize_path_key(se_path))
            .copied()
            .or_else(|| {
                if *se_size > 0 {
                    name_size_to_mv_id.get(&(lower_name.clone(), *se_size)).copied()
                } else {
                    None
                }
            })
            .or_else(|| {
                if name_counts.get(&lower_name).copied() == Some(1) {
                    name_to_mv_id.get(&lower_name).copied()
                } else {
                    None
                }
            });

        if let Some(mv_id) = mv_id_opt {
            matched_mv_ids.insert(mv_id);
            if let Some(se_tids) = se_tagged.get(se_fid) {
                for se_tid in se_tids {
                    if let Some(&mv_tid) = se_to_mv_tag.get(se_tid) {
                        pairs_to_insert.push((mv_id, mv_tid));
                    }
                }
            }
            if let Some((cnt, last)) = access_info {
                play_count_updates.push((mv_id, cnt, last));
            }
        } else {
            unmatched_videos += 1;
        }
    }

    let tag_links_added = db.bulk_insert_video_tags(&pairs_to_insert)?;
    let play_counts_updated = if import_play_counts {
        db.bulk_merge_play_counts(&play_count_updates)?
    } else {
        0
    };

    Ok(SceneExplorerImportResult {
        se_files_count: se_files.len(),
        se_tagged_links_count,
        tags_found: se_tags.len(),
        tags_created,
        matched_videos: matched_mv_ids.len(),
        tag_links_added,
        play_counts_updated,
        unmatched_videos,
    })
}
