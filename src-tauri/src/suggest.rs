use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::db::Database;
use crate::models::TagSuggestion;

fn extract_tokens(filename: &str) -> HashSet<String> {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename)
        .to_lowercase();

    let mut tokens = HashSet::new();
    for part in stem.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '_' | '-'
                    | '.'
                    | ','
                    | '['
                    | ']'
                    | '('
                    | ')'
                    | '{'
                    | '}'
                    | '【'
                    | '】'
                    | '（'
                    | '）'
                    | '「'
                    | '」'
                    | '・'
                    | '/'
                    | '\\'
                    | '#'
                    | '+'
                    | '&'
            )
    }) {
        let trimmed = part.trim();
        // 2文字以上かつ純粋な短い数字(01, 2など)や汎用解像度文字列はノイズになるため除外
        if trimmed.chars().count() < 2 {
            continue;
        }
        if trimmed.chars().all(|c| c.is_ascii_digit()) && trimmed.len() <= 3 {
            continue;
        }
        if matches!(
            trimmed,
            "mp4" | "mkv" | "avi" | "mov" | "webm" | "1080p" | "720p" | "480p" | "4k" | "hd" | "x264" | "h264" | "aac"
        ) {
            continue;
        }
        tokens.insert(trimmed.to_string());
    }
    tokens
}

fn parse_hist(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn hist_similarity(a: &[u8; 32], b: &[u8; 32]) -> f32 {
    let mut inter: u32 = 0;
    let mut sa: u32 = 0;
    let mut sb: u32 = 0;
    for i in 0..32 {
        inter += a[i].min(b[i]) as u32;
        sa += a[i] as u32;
        sb += b[i] as u32;
    }
    let denom = sa.max(sb);
    if denom == 0 {
        0.0
    } else {
        inter as f32 / denom as f32
    }
}

fn parent_dir_key(path: &str) -> String {
    Path::new(path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or("")
        .to_lowercase()
}

/// 選択動画に対して 5 つのローカル根拠から未付与のおすすめタグ上位 8 件を高速提案
pub fn suggest_tags_for_video(db: &Database, video_id: i64) -> Result<Vec<TagSuggestion>, String> {
    let all_tags = db.list_tags()?;
    if all_tags.is_empty() {
        return Ok(Vec::new());
    }

    let all_videos = db.list_videos_for_tag_suggest()?;
    let target = match all_videos.iter().find(|v| v.0 == video_id) {
        Some(v) => v,
        None => return Ok(Vec::new()),
    };

    let target_path_lower = target.1.to_lowercase();
    let target_name_lower = target.2.to_lowercase();
    let target_parent = parent_dir_key(&target.1);
    let target_tokens = extract_tokens(&target.2);
    let target_hist = parse_hist(&target.3);
    let target_tags: HashSet<i64> = target.4.iter().copied().collect();

    // tag_id -> (合計スコア, 最も寄与した理由と寄与度)
    let mut scores: HashMap<i64, (f32, &'static str, f32)> = HashMap::new();
    let mut add_score = |tid: i64, pts: f32, reason: &'static str| {
        if pts <= 0.0 || target_tags.contains(&tid) {
            return;
        }
        let entry = scores.entry(tid).or_insert((0.0, reason, 0.0));
        entry.0 += pts;
        if pts > entry.2 {
            entry.1 = reason;
            entry.2 = pts;
        }
    };

    // 1. ファイル名・パスにタグ名が直接含まれる
    for tag in &all_tags {
        if target_tags.contains(&tag.id) {
            continue;
        }
        let tname = tag.name.trim().to_lowercase();
        if tname.chars().count() < 2 {
            continue;
        }
        if target_name_lower.contains(&tname) {
            add_score(tag.id, 100.0, "ファイル名一致");
        } else if target_path_lower.contains(&tname) {
            add_score(tag.id, 75.0, "フォルダ名一致");
        }
    }

    // 2. 同フォルダ傾向 / 3. タグ共起 / 4. 似たファイル名 / 5. 似た映像（色彩）
    let mut same_dir_tagged_videos = 0usize;
    let mut same_dir_tag_counts: HashMap<i64, usize> = HashMap::new();
    let mut cooccur_counts: HashMap<i64, usize> = HashMap::new();
    let mut cooccur_base = 0usize;
    let mut token_tag_scores: HashMap<i64, f32> = HashMap::new();
    let mut color_tag_scores: HashMap<i64, f32> = HashMap::new();

    for (vid, path, filename, hist_hex, vtags) in &all_videos {
        if *vid == video_id || vtags.is_empty() {
            continue;
        }

        // 同フォルダ傾向
        if !target_parent.is_empty() && parent_dir_key(path) == target_parent {
            same_dir_tagged_videos += 1;
            for &tid in vtags {
                *same_dir_tag_counts.entry(tid).or_insert(0) += 1;
            }
        }

        // タグ共起（対象動画の既存タグと1つ以上共通している動画）
        if !target_tags.is_empty() {
            let overlap = vtags.iter().filter(|t| target_tags.contains(t)).count();
            if overlap > 0 {
                cooccur_base += overlap;
                for &tid in vtags {
                    if !target_tags.contains(&tid) {
                        *cooccur_counts.entry(tid).or_insert(0) += overlap;
                    }
                }
            }
        }

        // 似たファイル名（特徴語トークンの一致）
        if !target_tokens.is_empty() {
            let other_tokens = extract_tokens(filename);
            let common = target_tokens.intersection(&other_tokens).count();
            if common > 0 {
                let ratio = common as f32 / target_tokens.len().min(other_tokens.len()).max(1) as f32;
                let pts = (ratio * 35.0).min(35.0);
                for &tid in vtags {
                    if !target_tags.contains(&tid) {
                        let e = token_tag_scores.entry(tid).or_insert(0.0);
                        *e = (*e + pts).min(70.0);
                    }
                }
            }
        }

        // 似た映像（色彩ヒストグラム類似度 84% 以上）
        if let Some(ref th) = target_hist {
            if let Some(oh) = parse_hist(hist_hex) {
                let sim = hist_similarity(th, &oh);
                if sim >= 0.84 {
                    let pts = ((sim - 0.80) * 120.0).min(24.0);
                    for &tid in vtags {
                        if !target_tags.contains(&tid) {
                            let e = color_tag_scores.entry(tid).or_insert(0.0);
                            *e = (*e + pts).min(45.0);
                        }
                    }
                }
            }
        }
    }

    if same_dir_tagged_videos > 0 {
        for (tid, cnt) in same_dir_tag_counts {
            let ratio = cnt as f32 / same_dir_tagged_videos as f32;
            if ratio >= 0.25 {
                add_score(tid, (ratio * 60.0).min(60.0), "同フォルダ傾向");
            }
        }
    }

    if cooccur_base > 0 {
        for (tid, cnt) in cooccur_counts {
            let ratio = cnt as f32 / cooccur_base as f32;
            if ratio >= 0.15 {
                add_score(tid, (ratio * 55.0).min(55.0), "関連タグ");
            }
        }
    }

    for (tid, pts) in token_tag_scores {
        if pts >= 12.0 {
            add_score(tid, pts, "似たファイル名");
        }
    }

    for (tid, pts) in color_tag_scores {
        if pts >= 15.0 {
            add_score(tid, pts, "似た映像");
        }
    }

    let tag_info_map: HashMap<i64, (&str, &str)> = all_tags
        .iter()
        .map(|t| (t.id, (t.name.as_str(), t.color.as_str())))
        .collect();

    let mut results: Vec<TagSuggestion> = scores
        .into_iter()
        .filter_map(|(tid, (score, reason, _))| {
            let &(name, color) = tag_info_map.get(&tid)?;
            Some(TagSuggestion {
                tag_id: tid,
                name: name.to_string(),
                color: color.to_string(),
                score: (score * 10.0).round() / 10.0,
                reason: reason.to_string(),
            })
        })
        .collect();

    results.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.cmp(&b.name))
    });
    results.truncate(8);

    Ok(results)
}
