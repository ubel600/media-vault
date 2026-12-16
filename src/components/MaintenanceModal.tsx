import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { CheckCircle2, FileUp, RefreshCw, Settings, Trash2, X } from "lucide-react";
import { CacheCleanupResult, CacheStats, formatBytes } from "../types";

interface Props {
  onClose: () => void;
  onOpenSceneExplorer: () => void;
}

export const MaintenanceModal: React.FC<Props> = ({
  onClose,
  onOpenSceneExplorer,
}) => {
  const [stats, setStats] = useState<CacheStats | null>(null);
  const [loading, setLoading] = useState(true);
  const [cleaning, setCleaning] = useState(false);
  const [includeTranscoded, setIncludeTranscoded] = useState(false);
  const [includeMultiThumbs, setIncludeMultiThumbs] = useState(false);
  const [result, setResult] = useState<CacheCleanupResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadStats = async () => {
    setLoading(true);
    setError(null);
    try {
      const s = await invoke<CacheStats>("inspect_cache");
      setStats(s);
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    loadStats();
  }, []);

  const handleCleanup = async () => {
    setCleaning(true);
    setError(null);
    setResult(null);
    try {
      const res = await invoke<CacheCleanupResult>("cleanup_orphan_cache", {
        includeTranscoded,
        includeMultiThumbs,
      });
      setResult(res);
      await loadStats();
    } catch (err) {
      setError(String(err));
    } finally {
      setCleaning(false);
    }
  };

  const targetCount =
    (stats?.orphanThumbFiles ?? 0) +
    (includeTranscoded ? stats?.transcodedFiles ?? 0 : 0);

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="modal-panel modal-panel-sm"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-header">
          <div className="modal-title">
            <Settings size={16} />
            設定・メンテナンス
          </div>
          <button className="btn-icon" onClick={onClose} disabled={cleaning}>
            <X size={16} />
          </button>
        </div>

        <div className="modal-body">
          <div style={{ fontSize: 12, color: "var(--text-secondary)", lineHeight: 1.6 }}>
            すでに削除された動画に紐づく<strong>孤立サムネイルキャッシュ</strong>を確認・一括削除できます。
          </div>

          {loading ? (
            <div style={{ padding: 20, textAlign: "center", color: "var(--text-muted)" }}>
              キャッシュを確認中...
            </div>
          ) : stats ? (
            <div
              style={{
                background: "var(--bg-panel)",
                border: "1px solid var(--border)",
                borderRadius: 8,
                padding: 12,
                display: "flex",
                flexDirection: "column",
                gap: 8,
                fontSize: 12,
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between" }}>
                <span style={{ color: "var(--text-secondary)" }}>サムネイルキャッシュ合計</span>
                <strong>
                  {stats.totalThumbFiles}件（{formatBytes(stats.totalThumbBytes)}）
                </strong>
              </div>
              <div style={{ display: "flex", justifyContent: "space-between" }}>
                <span style={{ color: "#fca5a5" }}>孤立サムネイル（削除対象）</span>
                <strong style={{ color: stats.orphanThumbFiles > 0 ? "#fca5a5" : "#86efac" }}>
                  {stats.orphanThumbFiles}件（{formatBytes(stats.orphanThumbBytes)}）
                </strong>
              </div>
              <div style={{ display: "flex", justifyContent: "space-between" }}>
                <span style={{ color: "var(--text-secondary)" }}>変換再生一時キャッシュ</span>
                <strong>
                  {stats.transcodedFiles}件（{formatBytes(stats.transcodedBytes)}）
                </strong>
              </div>
            </div>
          ) : null}

          <label
            style={{
              display: "flex",
              alignItems: "center",
              gap: 6,
              fontSize: 12,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              checked={includeTranscoded}
              onChange={(e) => setIncludeTranscoded(e.target.checked)}
              disabled={cleaning}
            />
            変換再生用の一時キャッシュ（transcoded）も同時に削除する
          </label>

          <label
            style={{
              display: "flex",
              alignItems: "center",
              gap: 6,
              fontSize: 12,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              checked={includeMultiThumbs}
              onChange={(e) => setIncludeMultiThumbs(e.target.checked)}
              disabled={cleaning}
            />
            5枚サムネイルキャッシュをすべてクリアして作り直す
          </label>

          {error && (
            <div style={{ color: "#fca5a5", fontSize: 12 }}>{error}</div>
          )}

          {result && (
            <div
              style={{
                padding: "8px 12px",
                borderRadius: 6,
                background: "rgba(34,197,94,0.12)",
                border: "1px solid rgba(34,197,94,0.35)",
                color: "#86efac",
                fontSize: 12,
                display: "flex",
                alignItems: "center",
                gap: 6,
              }}
            >
              <CheckCircle2 size={15} />
              {result.deletedFiles}件を削除し、{formatBytes(result.freedBytes)} を解放しました
            </div>
          )}

          <div
            style={{
              marginTop: 6,
              paddingTop: 12,
              borderTop: "1px solid var(--border)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 10,
            }}
          >
            <div style={{ fontSize: 12, color: "var(--text-secondary)" }}>
              SceneExplorer からタグと再生回数を取込
            </div>
            <button
              className="btn btn-sm"
              disabled={cleaning}
              onClick={onOpenSceneExplorer}
              title="SceneExplorer の db.sqlite3 / .scexd からタグと再生回数をインポート"
            >
              <FileUp size={13} /> SceneExplorer 取込
            </button>
          </div>
        </div>

        <div className="modal-footer">
          <button className="btn" onClick={loadStats} disabled={loading || cleaning}>
            <RefreshCw size={13} /> 再計測
          </button>
          <div style={{ display: "flex", gap: 8 }}>
            <button className="btn" onClick={onClose} disabled={cleaning}>
              閉じる
            </button>
            <button
              className="btn btn-danger"
              disabled={cleaning || loading || (targetCount === 0 && !includeMultiThumbs)}
              onClick={handleCleanup}
            >
              <Trash2 size={13} />
              {cleaning
                ? "削除中..."
                : includeMultiThumbs
                ? "キャッシュを削除"
                : `不要キャッシュを削除 (${targetCount}件)`}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};
