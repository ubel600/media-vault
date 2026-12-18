import React, { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  CheckSquare,
  Copy,
  FolderOpen,
  Play,
  RefreshCw,
  Square,
  Trash2,
  X,
} from "lucide-react";
import {
  DuplicateGroup,
  VideoItem,
  formatBytes,
  formatDuration,
  thumbUrl,
} from "../types";

interface Props {
  onClose: () => void;
  onPlay: (video: VideoItem) => void;
  onDeleted: () => Promise<void>;
  onStartDuplicateAnalysis: () => Promise<void>;
  analyzedCount: number;
  totalCount: number;
}

export const DuplicateModal: React.FC<Props> = ({
  onClose,
  onPlay,
  onDeleted,
  onStartDuplicateAnalysis,
  analyzedCount,
  totalCount,
}) => {
  const unanalyzedCount = Math.max(0, totalCount - analyzedCount);
  const [minSimilarity, setMinSimilarity] = useState(80);
  const [useFrameMatch, setUseFrameMatch] = useState(true);
  const [useColorHist, setUseColorHist] = useState(true);
  const [useSequenceMatch, setUseSequenceMatch] = useState(true);

  const [groups, setGroups] = useState<DuplicateGroup[]>([]);
  const [visibleGroupCount, setVisibleGroupCount] = useState(40);
  const [loading, setLoading] = useState(true);
  const [selectedForDelete, setSelectedForDelete] = useState<Set<number>>(
    new Set()
  );
  const [useTrash, setUseTrash] = useState(true);
  const [transferTags, setTransferTags] = useState(true);
  const [deleting, setDeleting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  const runDetection = async (
    threshold = minSimilarity,
    f = useFrameMatch,
    c = useColorHist,
    s = useSequenceMatch
  ) => {
    setLoading(true);
    setMessage(null);
    try {
      const res = await invoke<DuplicateGroup[]>("find_duplicates", {
        options: {
          minSimilarity: threshold,
          useFrameMatch: f,
          useColorHist: c,
          useSequenceMatch: s,
        },
      });
      setGroups(res);
      setVisibleGroupCount(40);
      // 初期状態では「最高解像度（先頭）を残して、解像度が小さい方をすべて自動選択」
      const autoSelected = new Set<number>();
      for (const g of res) {
        for (let i = 1; i < g.items.length; i++) {
          autoSelected.add(g.items[i].video.id);
        }
      }
      setSelectedForDelete(autoSelected);
    } catch (err) {
      setMessage(`検出エラー: ${err}`);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    runDetection(minSimilarity, useFrameMatch, useColorHist, useSequenceMatch);
  }, []);

  const toggleSelect = (id: number) => {
    setSelectedForDelete((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const selectKeepBestResolution = () => {
    const next = new Set<number>();
    for (const g of groups) {
      for (let i = 1; i < g.items.length; i++) {
        next.add(g.items[i].video.id);
      }
    }
    setSelectedForDelete(next);
  };

  const selectKeepLargestFile = () => {
    const next = new Set<number>();
    for (const g of groups) {
      let bestIdx = 0;
      for (let i = 1; i < g.items.length; i++) {
        if (g.items[i].video.size > g.items[bestIdx].video.size) {
          bestIdx = i;
        }
      }
      g.items.forEach((item, idx) => {
        if (idx !== bestIdx) next.add(item.video.id);
      });
    }
    setSelectedForDelete(next);
  };

  const selectKeepBestResAndLongest = () => {
    const next = new Set<number>();
    for (const g of groups) {
      let bestIdx = 0;
      for (let i = 1; i < g.items.length; i++) {
        const cur = g.items[i].video;
        const best = g.items[bestIdx].video;
        const curPixels = cur.width * cur.height;
        const bestPixels = best.width * best.height;
        if (
          curPixels > bestPixels ||
          (curPixels === bestPixels && cur.durationMs > best.durationMs) ||
          (curPixels === bestPixels && cur.durationMs === best.durationMs && cur.size > best.size)
        ) {
          bestIdx = i;
        }
      }
      g.items.forEach((item, idx) => {
        if (idx !== bestIdx) next.add(item.video.id);
      });
    }
    setSelectedForDelete(next);
  };

  const totalSelectedBytes = useMemo(() => {
    let sum = 0;
    for (const g of groups) {
      for (const item of g.items) {
        if (selectedForDelete.has(item.video.id)) {
          sum += item.video.size;
        }
      }
    }
    return sum;
  }, [groups, selectedForDelete]);

  const handleExecuteDelete = async () => {
    if (selectedForDelete.size === 0) return;
    setDeleting(true);
    setMessage(null);
    let totalDeleted = 0;
    const deletedIds = new Set<number>();

    try {
      for (const g of groups) {
        const toDelete = g.items
          .filter((it) => selectedForDelete.has(it.video.id))
          .map((it) => it.video.id);
        if (toDelete.length === 0) continue;

        const keeper = g.items.find((it) => !selectedForDelete.has(it.video.id));
        const count = await invoke<number>("delete_videos", {
          videoIds: toDelete,
          useTrash,
          transferTagsTo: transferTags && keeper ? keeper.video.id : null,
        });
        if (count > 0) {
          totalDeleted += count;
          for (const id of toDelete) deletedIds.add(id);
        }
      }

      // 全動画の重複検出をやり直さず、現在の表示リストから削除済みだけ即座に取り除く
      if (deletedIds.size > 0) {
        setGroups((prev) =>
          prev
            .map((g) => {
              const remaining = g.items.filter((it) => !deletedIds.has(it.video.id));
              if (remaining.length < 2) return null;
              const reclaimable = remaining
                .slice(1)
                .reduce((sum, it) => sum + it.video.size, 0);
              return { ...g, items: remaining, totalReclaimableBytes: reclaimable };
            })
            .filter((g): g is DuplicateGroup => g !== null)
        );
        setSelectedForDelete((prev) => {
          const next = new Set(prev);
          for (const id of deletedIds) next.delete(id);
          return next;
        });
        // メイン画面の一覧・統計はバックグラウンドで更新（モーダル操作を待たせない）
        void onDeleted();
      }
      setMessage(
        `${totalDeleted}件の類似動画を${useTrash ? "ゴミ箱へ移動" : "完全に削除"}しました`
      );
    } catch (err) {
      setMessage(`削除エラー: ${err}`);
    } finally {
      setDeleting(false);
    }
  };

  return (
    <div className="modal-backdrop">
      <div className="modal-panel" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <div className="modal-title">
            <Copy size={17} />
            類似・重複動画の検出と削除（解像度違い・広告挿入対応）
          </div>
          <button className="btn-icon" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        {/* 検知設定パネル */}
        <div
          style={{
            padding: "10px 18px",
            borderBottom: "1px solid var(--border)",
            background: "var(--bg-panel)",
            display: "flex",
            flexDirection: "column",
            gap: 8,
          }}
        >
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
              flexWrap: "wrap",
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
              <span style={{ fontSize: 12, color: "var(--text-secondary)" }}>
                一致率の閾値:{" "}
                <strong style={{ color: "#93c5fd" }}>{minSimilarity}% 以上</strong>
              </span>
              <input
                type="range"
                min={50}
                max={98}
                step={2}
                value={minSimilarity}
                onChange={(e) => setMinSimilarity(Number(e.target.value))}
              />
              <button
                className="btn btn-sm btn-primary"
                onClick={() =>
                  runDetection(
                    minSimilarity,
                    useFrameMatch,
                    useColorHist,
                    useSequenceMatch
                  )
                }
                disabled={loading}
              >
                <RefreshCw size={12} /> 再検出
              </button>
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
              <button
                className="btn btn-sm"
                onClick={selectKeepBestResAndLongest}
                disabled={groups.length === 0}
                title="各グループで最高解像度・最長時間の1本を残し、それ以外をすべて削除対象に選択"
              >
                高解像度+最長時間を残す
              </button>
              <button
                className="btn btn-sm"
                onClick={selectKeepBestResolution}
                disabled={groups.length === 0}
                title="各グループで最高解像度を残し、解像度が小さい方をすべて削除対象に選択"
              >
                低解像度を選択
              </button>
              <button
                className="btn btn-sm"
                onClick={selectKeepLargestFile}
                disabled={groups.length === 0}
              >
                小サイズを選択
              </button>
              <button
                className="btn btn-sm"
                onClick={() => setSelectedForDelete(new Set())}
                disabled={selectedForDelete.size === 0}
              >
                選択解除
              </button>
            </div>
          </div>

          {/* 3方式の切替 */}
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: 14,
              flexWrap: "wrap",
              fontSize: 11,
              color: "var(--text-secondary)",
            }}
          >
            <span style={{ color: "var(--text-muted)", fontWeight: 600 }}>
              検知エンジン:
            </span>
            <label style={{ display: "flex", alignItems: "center", gap: 5, cursor: "pointer" }}>
              <input
                type="checkbox"
                checked={useFrameMatch}
                onChange={(e) => setUseFrameMatch(e.target.checked)}
              />
              ① 多点フレーム照合（解像度違い・広告挿入）
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 5, cursor: "pointer" }}>
              <input
                type="checkbox"
                checked={useColorHist}
                onChange={(e) => setUseColorHist(e.target.checked)}
              />
              ② 色彩ヒストグラム（黒帯・クロップ）
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 5, cursor: "pointer" }}>
              <input
                type="checkbox"
                checked={useSequenceMatch}
                onChange={(e) => setUseSequenceMatch(e.target.checked)}
              />
              ③ 時系列シーケンス（途中CM貫通・誤検知防止）
            </label>
            <button
              className={`btn btn-sm ${unanalyzedCount > 0 ? "btn-primary" : ""}`}
              style={{ marginLeft: "auto" }}
              onClick={async () => {
                await onStartDuplicateAnalysis();
                onClose();
              }}
              title="重複チェックが未解析の動画に対して類似解析データを生成します"
            >
              {unanalyzedCount > 0
                ? `未解析の動画を解析 (${unanalyzedCount}件)`
                : "解析済み（再確認）"}
            </button>
          </div>
        </div>

        <div
          className="modal-body"
          onScroll={(e) => {
            const el = e.currentTarget;
            if (
              visibleGroupCount < groups.length &&
              el.scrollTop + el.clientHeight >= el.scrollHeight - 300
            ) {
              setVisibleGroupCount((c) => Math.min(groups.length, c + 40));
            }
          }}
        >
          {message && (
            <div
              style={{
                padding: "8px 12px",
                borderRadius: 6,
                background: "rgba(59,130,246,0.14)",
                border: "1px solid rgba(59,130,246,0.35)",
                color: "#bfdbfe",
              }}
            >
              {message}
            </div>
          )}

          {loading ? (
            <div
              style={{
                padding: 40,
                textAlign: "center",
                color: "var(--text-secondary)",
              }}
            >
              3方式の類似データを高速照合中...
            </div>
          ) : groups.length === 0 ? (
            <div
              style={{
                padding: 48,
                textAlign: "center",
                color: "var(--text-secondary)",
                lineHeight: 1.7,
              }}
            >
              一致率 {minSimilarity}% 以上の類似・重複動画は見つかりませんでした。
              <br />
              <span style={{ fontSize: 11, color: "var(--text-muted)" }}>
                重複解析済: {analyzedCount} / {totalCount} 本
                {unanalyzedCount > 0
                  ? `（未解析が ${unanalyzedCount} 本あります。右上の「未解析の動画を解析」を実行してください）`
                  : ""}
              </span>
            </div>
          ) : (
            <>
              {groups.slice(0, visibleGroupCount).map((group) => (
              <div key={group.groupId} className="dup-group">
                <div className="dup-group-header">
                  <strong>
                    類似グループ #{group.groupId}（{group.items.length}本）
                  </strong>
                  <span style={{ color: "var(--text-secondary)" }}>
                    最大削減可能: {formatBytes(group.totalReclaimableBytes)}
                  </span>
                </div>

                {group.items.map((item, idx) => {
                  const marked = selectedForDelete.has(item.video.id);
                  return (
                    <div
                      key={item.video.id}
                      className={`dup-row ${marked ? "marked-delete" : ""}`}
                    >
                      <button
                        className="btn-icon"
                        onClick={() => toggleSelect(item.video.id)}
                        title={marked ? "削除対象から外す" : "削除対象に選択"}
                      >
                        {marked ? (
                          <CheckSquare size={18} color="#f87171" />
                        ) : (
                          <Square size={18} />
                        )}
                      </button>

                      <img
                        src={thumbUrl(item.video.id)}
                        alt={item.video.filename}
                        className="dup-thumb"
                        loading="lazy"
                        decoding="async"
                        onClick={() => onPlay(item.video)}
                        title="クリックして別ウィンドウで確認再生"
                      />

                      <div style={{ flex: 1, minWidth: 0 }}>
                        <div
                          style={{
                            display: "flex",
                            alignItems: "center",
                            gap: 6,
                            marginBottom: 4,
                            flexWrap: "wrap",
                          }}
                        >
                          <span
                            style={{
                              fontWeight: 600,
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                              maxWidth: 340,
                            }}
                          >
                            {item.video.filename}
                          </span>
                          {idx === 0 ? (
                            <span className="badge-best">最高解像度（残す）</span>
                          ) : (
                            <>
                              <span className="badge-sim">
                                総合一致率 {item.similarityPercent}%
                              </span>
                              <span
                                style={{
                                  fontSize: 10,
                                  color: "var(--text-muted)",
                                  background: "rgba(255,255,255,0.04)",
                                  padding: "1px 6px",
                                  borderRadius: 4,
                                }}
                              >
                                フレーム {item.frameScore}% / 色彩{" "}
                                {item.colorScore}% / 時系列 {item.sequenceScore}%
                              </span>
                            </>
                          )}
                        </div>
                        <div
                          style={{
                            fontSize: 11,
                            color: "var(--text-secondary)",
                            display: "flex",
                            gap: 12,
                            flexWrap: "wrap",
                          }}
                        >
                          <span>
                            解像度:{" "}
                            <strong>
                              {item.video.width}×{item.video.height}
                            </strong>
                          </span>
                          <span>
                            容量: <strong>{formatBytes(item.video.size)}</strong>
                          </span>
                          <span>
                            長さ: {formatDuration(item.video.durationMs)}
                          </span>
                          {item.video.codec && (
                            <span>コーデック: {item.video.codec}</span>
                          )}
                        </div>
                        <div
                          style={{
                            fontSize: 11,
                            color: "var(--text-muted)",
                            overflow: "hidden",
                            textOverflow: "ellipsis",
                            whiteSpace: "nowrap",
                            marginTop: 2,
                          }}
                          title={item.video.path}
                        >
                          {item.video.path}
                        </div>
                      </div>

                      <div style={{ display: "flex", gap: 4 }}>
                        <button
                          className="btn-icon"
                          title="別ウィンドウで再生確認"
                          onClick={() => onPlay(item.video)}
                        >
                          <Play size={15} />
                        </button>
                        <button
                          className="btn-icon"
                          title="エクスプローラーで表示"
                          onClick={() =>
                            invoke("reveal_in_explorer", {
                              videoId: item.video.id,
                            })
                          }
                        >
                          <FolderOpen size={15} />
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            ))}
              {visibleGroupCount < groups.length && (
                <div style={{ textAlign: "center", padding: "8px 0 4px", flexShrink: 0 }}>
                  <button
                    className="btn"
                    onClick={() =>
                      setVisibleGroupCount((c) => Math.min(groups.length, c + 40))
                    }
                  >
                    さらに 40 グループを表示（表示中: {visibleGroupCount} / {groups.length} グループ）
                  </button>
                </div>
              )}
            </>
          )}
        </div>

        <div className="modal-footer">
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: 14,
              flexWrap: "wrap",
            }}
          >
            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: 6,
                cursor: "pointer",
              }}
            >
              <input
                type="checkbox"
                checked={useTrash}
                onChange={(e) => setUseTrash(e.target.checked)}
              />
              ゴミ箱へ移動（安全）
            </label>
            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: 6,
                cursor: "pointer",
              }}
            >
              <input
                type="checkbox"
                checked={transferTags}
                onChange={(e) => setTransferTags(e.target.checked)}
              />
              残す動画へタグを引き継ぐ
            </label>
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
            <span style={{ fontSize: 12, color: "var(--text-secondary)" }}>
              削除対象: {selectedForDelete.size}件（
              {formatBytes(totalSelectedBytes)}）
            </span>
            <button
              className="btn btn-danger"
              disabled={deleting || selectedForDelete.size === 0}
              onClick={handleExecuteDelete}
            >
              <Trash2 size={14} />
              {deleting
                ? "削除中..."
                : useTrash
                ? "選択した重複をゴミ箱へ"
                : "選択した重複を完全削除"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};
