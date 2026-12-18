use std::collections::HashMap;

use rayon::prelude::*;

use crate::models::{DuplicateGroup, DuplicateItem, DuplicateSearchOptions, VideoItem};

/// 単色・真っ黒な暗転・白飛びなど情報量が極端に少ない dHash かどうか判定
#[inline]
fn is_informative_hash(h: u64) -> bool {
    let ones = h.count_ones();
    ones > 4 && ones < 60
}

/// 16進文字列から 64bit dHash の配列（情報量のある有効フレームのみ）をパース
fn parse_phash_list(hex: &str) -> Vec<u64> {
    if hex.len() < 16 || hex.len() % 16 != 0 {
        return Vec::new();
    }
    let count = hex.len() / 16;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        if let Ok(v) = u64::from_str_radix(&hex[i * 16..(i + 1) * 16], 16) {
            if is_informative_hash(v) {
                out.push(v);
            }
        }
    }
    // 有効フレームが少なすぎる動画（ほぼ全編暗転や静止単色など）は誤検知防止のため対象外
    if out.len() < 4 {
        return Vec::new();
    }
    out
}

/// 64文字HEXから 32ビン色彩ヒストグラムをパース
fn parse_color_hist(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[inline]
fn hamming64(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// 1フレームのハミング距離 (0..64) を直感的な類似度 (0.0..1.0) に変換
/// ランダムな別画像同士の平均距離は ~32 のため、距離 24 以上はほぼ非一致(0.0)とみなす
#[inline]
fn frame_similarity(dist: u32) -> f32 {
    if dist >= 24 {
        0.0
    } else {
        1.0 - (dist as f32 / 24.0)
    }
}

/// 方式1: 多点フレーム・1対1ベストマッチ照合 (0.0〜100.0%)
/// 同じ相手フレームを何度でも使い回す誤検知を防ぐため、1対1マッチングで評価する。
/// 解像度違い・前後の広告追加・途中CM挿入に非常に強い（スタック配列でゼロアロケーション）。
fn compute_frame_best_match(a: &[u64], b: &[u64]) -> (f32, u32) {
    if a.len() < 4 || b.len() < 4 {
        return (0.0, 64);
    }

    let dir_score = |src: &[u64], dst: &[u64]| -> (f32, u32) {
        let len_s = src.len().min(32);
        let len_d = dst.len().min(32);
        let mut best_dists = [64u32; 32];
        let mut used_dst: u32 = 0;

        for (i, &ha) in src.iter().take(len_s).enumerate() {
            let mut min_d = 64u32;
            let mut best_j = usize::MAX;
            for (j, &hb) in dst.iter().take(len_d).enumerate() {
                if (used_dst & (1u32 << j)) != 0 {
                    continue;
                }
                let d = hamming64(ha, hb);
                if d < min_d {
                    min_d = d;
                    best_j = j;
                    if min_d == 0 {
                        break;
                    }
                }
            }
            if best_j != usize::MAX {
                used_dst |= 1u32 << best_j;
                best_dists[i] = min_d;
            }
        }
        best_dists[..len_s].sort_unstable();

        // 広告・イントロ/アウトロ分の外れ値 (最大25%) を除外して上位75%で評価
        let keep = ((len_s as f32 * 0.75).ceil() as usize).max(1).min(len_s);
        let slice = &best_dists[..keep];
        let mut sum_sim = 0.0_f32;
        let mut sum_dist = 0u32;
        for &d in slice {
            sum_sim += frame_similarity(d);
            sum_dist += d;
        }
        let avg_sim = sum_sim / keep as f32;
        let avg_dist = (sum_dist as f32 / keep as f32).round() as u32;
        (avg_sim * 100.0, avg_dist)
    };

    // 短い側を基準に照合（片方に広告が追加されている場合に対応しつつ誤検知を抑制）
    if a.len() <= b.len() {
        dir_score(a, b)
    } else {
        dir_score(b, a)
    }
}

/// 方式2: カラーヒストグラム（色彩分布）類似度 (0.0〜100.0%)
/// 黒帯・クロップ・ロゴ追加・リサイズ・アスペクト比変化に強い。
fn compute_color_hist_score(a: Option<&[u8; 32]>, b: Option<&[u8; 32]>) -> Option<f32> {
    let (ha, hb) = (a?, b?);
    let mut inter: u32 = 0;
    let mut sum_a: u32 = 0;
    let mut sum_b: u32 = 0;
    for i in 0..32 {
        inter += (ha[i].min(hb[i])) as u32;
        sum_a += ha[i] as u32;
        sum_b += hb[i] as u32;
    }
    let denom = sum_a.max(sum_b);
    if denom == 0 {
        return Some(0.0);
    }
    Some((inter as f32 / denom as f32 * 100.0).clamp(0.0, 100.0))
}

/// 方式3: 時間順シーケンス（重み付き LCS）照合 (0.0〜100.0%)
/// 途中に CM が挟まっても本編シーンの再生順序は保たれる特性を利用し、
/// 誤検知を抑えながら広告挿入動画を正確に貫通検知する（スタック配列2行でゼロアロケーション）。
fn compute_sequence_lcs_score(a: &[u64], b: &[u64]) -> f32 {
    let n = a.len().min(32);
    let m = b.len().min(32);
    if n == 0 || m == 0 {
        return 0.0;
    }

    let mut prev = [0.0_f32; 33];
    let mut curr = [0.0_f32; 33];
    for i in 0..n {
        curr[0] = 0.0;
        let ha = a[i];
        for j in 0..m {
            let sim = frame_similarity(hamming64(ha, b[j]));
            // ハミング距離が 14 以下 (sim >= 0.41) の類似フレームのみ順序一致として加算
            let match_gain = if sim >= 0.41 { sim } else { 0.0 };
            let diag = prev[j] + match_gain;
            let skip = curr[j].max(prev[j + 1]);
            curr[j + 1] = diag.max(skip);
        }
        prev[..=m].copy_from_slice(&curr[..=m]);
    }

    // 広告によるフレーム欠損を最大25%許容した基準長で正規化
    let base_len = (n.min(m) as f32 * 0.75).max(1.0);
    ((prev[m] / base_len) * 100.0).clamp(0.0, 100.0)
}

#[derive(Debug, Clone, Copy)]
struct MatchScores {
    total: f32,
    frame: f32,
    color: f32,
    sequence: f32,
    avg_dist: u32,
}

fn evaluate_pair(
    a_hashes: &[u64],
    a_hist: Option<&[u8; 32]>,
    b_hashes: &[u64],
    b_hist: Option<&[u8; 32]>,
    use_frame: bool,
    use_color: bool,
    use_seq: bool,
) -> MatchScores {
    let (frame_score, avg_dist) = compute_frame_best_match(a_hashes, b_hashes);
    let color_opt = compute_color_hist_score(a_hist, b_hist);
    let color_score = color_opt.unwrap_or(0.0);
    let seq_score = compute_sequence_lcs_score(a_hashes, b_hashes);

    let mut weighted_sum = 0.0_f32;
    let mut weight_total = 0.0_f32;

    if use_frame {
        weighted_sum += frame_score * 0.45;
        weight_total += 0.45;
    }
    if use_seq {
        weighted_sum += seq_score * 0.35;
        weight_total += 0.35;
    }
    if use_color && color_opt.is_some() {
        weighted_sum += color_score * 0.20;
        weight_total += 0.20;
    }

    let total = if weight_total > 0.0 {
        (weighted_sum / weight_total).clamp(0.0, 100.0)
    } else {
        frame_score
    };

    MatchScores {
        total: (total * 10.0).round() / 10.0,
        frame: (frame_score * 10.0).round() / 10.0,
        color: (color_score * 10.0).round() / 10.0,
        sequence: (seq_score * 10.0).round() / 10.0,
        avg_dist,
    }
}

/// 早期足切り付き高速ペア判定（残りの項目が満点でも min_similarity に届かなければ即スキップ）
fn is_pair_match_fast(
    a_hashes: &[u64],
    a_hist: Option<&[u8; 32]>,
    b_hashes: &[u64],
    b_hist: Option<&[u8; 32]>,
    use_frame: bool,
    use_color: bool,
    use_seq: bool,
    min_similarity: f32,
) -> bool {
    let color_opt = if use_color {
        compute_color_hist_score(a_hist, b_hist)
    } else {
        None
    };

    let w_frame = if use_frame { 0.45_f32 } else { 0.0 };
    let w_seq = if use_seq { 0.35_f32 } else { 0.0 };
    let w_color = if color_opt.is_some() { 0.20_f32 } else { 0.0 };
    let weight_total = w_frame + w_seq + w_color;

    if weight_total <= 0.0 {
        let (frame_score, _) = compute_frame_best_match(a_hashes, b_hashes);
        return frame_score >= min_similarity - 0.05;
    }

    let threshold_weighted = (min_similarity - 0.05) * weight_total;
    let color_weighted = color_opt.unwrap_or(0.0) * w_color;

    // 色彩スコアだけで残り満点 (w_frame + w_seq) * 100 でも届かないなら即スキップ
    if color_weighted + (w_frame + w_seq) * 100.0 < threshold_weighted {
        return false;
    }

    let frame_weighted = if use_frame {
        let (frame_score, _) = compute_frame_best_match(a_hashes, b_hashes);
        frame_score * w_frame
    } else {
        0.0
    };

    // フレーム＋色彩スコアで残り LCS が満点でも届かないなら重い LCS を丸ごとスキップ
    if color_weighted + frame_weighted + w_seq * 100.0 < threshold_weighted {
        return false;
    }

    let seq_weighted = if use_seq {
        compute_sequence_lcs_score(a_hashes, b_hashes) * w_seq
    } else {
        0.0
    };

    let total = ((color_weighted + frame_weighted + seq_weighted) / weight_total).clamp(0.0, 100.0);
    let rounded = (total * 10.0).round() / 10.0;
    rounded >= min_similarity
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

/// 3方式（多点フレーム・色彩ヒストグラム・時系列LCS）で解像度違い・広告挿入動画を高速検知
pub fn find_duplicate_groups(
    items: Vec<(VideoItem, String, String)>,
    options: &DuplicateSearchOptions,
) -> Vec<DuplicateGroup> {
    let min_similarity = options.min_similarity.unwrap_or(80.0).clamp(40.0, 99.0);
    let use_frame = options.use_frame_match.unwrap_or(true);
    let use_color = options.use_color_hist.unwrap_or(true);
    let use_seq = options.use_sequence_match.unwrap_or(true);

    let mut parsed: Vec<(VideoItem, Vec<u64>, Option<[u8; 32]>)> = items
        .into_iter()
        .filter_map(|(v, h_hex, c_hex)| {
            let hashes = parse_phash_list(&h_hex);
            if hashes.is_empty() {
                return None;
            }
            let hist = parse_color_hist(&c_hex);
            Some((v, hashes, hist))
        })
        .collect();

    if parsed.len() < 2 {
        return Vec::new();
    }

    // 長さ昇順ソート
    parsed.sort_by_key(|(v, _, _)| v.duration_ms);

    let n = parsed.len();
    // Rayon で全 CPU コア並列に一致ペアを抽出（早期足切り＋ゼロアロケーション）
    let matched_pairs: Vec<(usize, usize)> = (0..n)
        .into_par_iter()
        .flat_map_iter(|i| {
            let dur_i = parsed[i].0.duration_ms;
            // 広告挿入（前後・途中CM）を考慮し、長さの2倍または+3分までを比較対象に許容
            let max_dur_j = if dur_i > 0 {
                (dur_i * 2).max(dur_i + 180_000)
            } else {
                i64::MAX
            };

            let mut local = Vec::new();
            let a_hashes = &parsed[i].1;
            let a_hist = parsed[i].2.as_ref();

            for j in (i + 1)..n {
                let dur_j = parsed[j].0.duration_ms;
                if dur_i > 0 && dur_j > max_dur_j {
                    break;
                }
                if is_pair_match_fast(
                    a_hashes,
                    a_hist,
                    &parsed[j].1,
                    parsed[j].2.as_ref(),
                    use_frame,
                    use_color,
                    use_seq,
                    min_similarity,
                ) {
                    local.push((i, j));
                }
            }
            local
        })
        .collect();

    let mut uf = UnionFind::new(n);
    for (i, j) in matched_pairs {
        uf.union(i, j);
    }

    // グループ収集
    let mut groups_map: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        let root = uf.find(i);
        groups_map.entry(root).or_default().push(i);
    }

    let mut groups: Vec<DuplicateGroup> = Vec::new();
    let mut group_counter = 1usize;

    for (_, mut indices) in groups_map {
        if indices.len() < 2 {
            continue;
        }

        // 高解像度（総ピクセル数）降順 → ビットレート降順 → ファイルサイズ降順
        // 先頭が最高解像度、2番目以降が「解像度が小さい方（削除推奨）」になる
        indices.sort_by(|&a, &b| {
            let va = &parsed[a].0;
            let vb = &parsed[b].0;
            let px_a = (va.width as i64) * (va.height as i64);
            let px_b = (vb.width as i64) * (vb.height as i64);
            px_b.cmp(&px_a)
                .then_with(|| vb.bitrate.cmp(&va.bitrate))
                .then_with(|| vb.size.cmp(&va.size))
        });

        let best_idx = indices[0];
        let mut group_items = Vec::with_capacity(indices.len());
        let mut reclaimable: i64 = 0;

        for (pos, &idx) in indices.iter().enumerate() {
            let v = &parsed[idx].0;
            if pos == 0 {
                group_items.push(DuplicateItem {
                    video: v.clone(),
                    distance_to_best: 0,
                    similarity_percent: 100.0,
                    frame_score: 100.0,
                    color_score: 100.0,
                    sequence_score: 100.0,
                });
            } else {
                reclaimable += v.size;
                let scores = evaluate_pair(
                    &parsed[best_idx].1,
                    parsed[best_idx].2.as_ref(),
                    &parsed[idx].1,
                    parsed[idx].2.as_ref(),
                    use_frame,
                    use_color,
                    use_seq,
                );
                group_items.push(DuplicateItem {
                    video: v.clone(),
                    distance_to_best: scores.avg_dist,
                    similarity_percent: scores.total,
                    frame_score: scores.frame,
                    color_score: scores.color,
                    sequence_score: scores.sequence,
                });
            }
        }

        groups.push(DuplicateGroup {
            group_id: group_counter,
            items: group_items,
            total_reclaimable_bytes: reclaimable,
        });
        group_counter += 1;
    }

    // 削減可能容量が大きいグループ順にソート
    groups.sort_by(|a, b| b.total_reclaimable_bytes.cmp(&a.total_reclaimable_bytes));
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{compute_video_fingerprints, generate_thumbnail, probe_video};
    use std::process::Command;

    #[test]
    fn detects_same_content_with_different_resolution_and_ad_insertion() {
        let tmp = std::env::temp_dir().join("mediavault_dup_v2_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::create_dir_all(&tmp);

        let vid_hd = tmp.join("main_720p.mp4");
        let vid_sd_with_ad = tmp.join("main_360p_with_ad.mp4");
        let vid_diff = tmp.join("different_720p.mp4");
        let thumb_hd = tmp.join("main_720p.jpg");

        // 本編 8秒 (1280x720)
        let ok1 = Command::new("ffmpeg")
            .args([
                "-y", "-loglevel", "error",
                "-f", "lavfi", "-i", "testsrc2=size=1280x720:duration=8:rate=24",
                "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
            ])
            .arg(&vid_hd)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok1, "HDテスト動画の生成に失敗");

        // 冒頭に1.5秒の広告映像（別ソース smptebars）を挟みつつ本編を 640x360 に低解像度化
        let ok2 = Command::new("ffmpeg")
            .args([
                "-y", "-loglevel", "error",
                "-f", "lavfi", "-i", "smptebars=size=640x360:duration=1.5:rate=24",
                "-i",
            ])
            .arg(&vid_hd)
            .args([
                "-filter_complex",
                "[1:v]scale=640:360[m];[0:v][m]concat=n=2:v=1:a=0[v]",
                "-map", "[v]",
                "-c:v", "libx264", "-preset", "ultrafast", "-crf", "28", "-pix_fmt", "yuv420p",
            ])
            .arg(&vid_sd_with_ad)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok2, "広告入りSDテスト動画の生成に失敗");

        // 全く別の映像 8秒 (1280x720)
        let ok3 = Command::new("ffmpeg")
            .args([
                "-y", "-loglevel", "error",
                "-f", "lavfi", "-i", "mandelbrot=size=1280x720:rate=24", "-t", "8",
                "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
            ])
            .arg(&vid_diff)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok3, "別映像テスト動画の生成に失敗");

        let p_hd = probe_video(&vid_hd);
        let p_sd = probe_video(&vid_sd_with_ad);
        let p_diff = probe_video(&vid_diff);
        assert_eq!((p_hd.width, p_hd.height), (1280, 720));
        assert_eq!((p_sd.width, p_sd.height), (640, 360));
        assert!(generate_thumbnail(&vid_hd, &thumb_hd, p_hd.duration_ms));

        let (h_hd, c_hd) = compute_video_fingerprints(&vid_hd, p_hd.duration_ms).expect("HD fp");
        let (h_sd, c_sd) =
            compute_video_fingerprints(&vid_sd_with_ad, p_sd.duration_ms).expect("SD fp");
        let (h_diff, c_diff) =
            compute_video_fingerprints(&vid_diff, p_diff.duration_ms).expect("DIFF fp");

        let make_item = |id: i64, name: &str, p: &crate::media::ProbeInfo, size: i64| VideoItem {
            id,
            path: name.to_string(),
            filename: name.to_string(),
            folder_path: tmp.to_string_lossy().to_string(),
            size,
            mtime: 0,
            duration_ms: p.duration_ms,
            width: p.width,
            height: p.height,
            codec: p.codec.clone(),
            bitrate: p.bitrate,
            thumb_ready: true,
            thumb_failed: false,
            phash_ready: true,
            play_count: 0,
            last_played_at: 0,
            tags: vec![],
            created_at: 0,
        };

        let opts = DuplicateSearchOptions {
            min_similarity: Some(80.0),
            use_frame_match: Some(true),
            use_color_hist: Some(true),
            use_sequence_match: Some(true),
        };

        let groups = find_duplicate_groups(
            vec![
                (make_item(1, "main_720p.mp4", &p_hd, 800_000), h_hd, c_hd),
                (
                    make_item(2, "main_360p_with_ad.mp4", &p_sd, 300_000),
                    h_sd,
                    c_sd,
                ),
                (
                    make_item(3, "different_720p.mp4", &p_diff, 700_000),
                    h_diff,
                    c_diff,
                ),
            ],
            &opts,
        );

        let _ = std::fs::remove_dir_all(&tmp);

        assert_eq!(
            groups.len(),
            1,
            "解像度違い＋広告挿入の2本が1グループとして検出されるべき"
        );
        assert_eq!(groups[0].items.len(), 2);
        assert_eq!(groups[0].items[0].video.id, 1, "先頭は高解像度(720p)であるべき");
        assert_eq!(
            groups[0].items[1].video.id, 2,
            "2番目は低解像度(360p・広告入り)であるべき"
        );
        assert!(
            groups[0].items[1].similarity_percent >= 80.0,
            "総合一致率は80%以上になるべき (実際: {}%, frame: {}%, color: {}%, seq: {}%)",
            groups[0].items[1].similarity_percent,
            groups[0].items[1].frame_score,
            groups[0].items[1].color_score,
            groups[0].items[1].sequence_score
        );
    }
}
