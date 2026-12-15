import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { CheckCircle2, FileUp, FolderOpen, X } from "lucide-react";
import { SceneExplorerImportResult, SceneExplorerPaths } from "../types";

interface Props {
  onClose: () => void;
  onImported: () => Promise<void>;
}

export const SceneExplorerImportModal: React.FC<Props> = ({
  onClose,
  onImported,
}) => {
  const [dbPath, setDbPath] = useState(
    () => localStorage.getItem("mv_se_db_path") ?? ""
  );
  const [scexdPath, setScexdPath] = useState(
    () => localStorage.getItem("mv_se_scexd_path") ?? ""
  );
  const [importPlayCounts, setImportPlayCounts] = useState(true);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<SceneExplorerImportResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  const updateDbPath = (val: string) => {
    setDbPath(val);
    localStorage.setItem("mv_se_db_path", val);
  };

  const updateScexdPath = (val: string) => {
    setScexdPath(val);
    localStorage.setItem("mv_se_scexd_path", val);
  };

  useEffect(() => {
    const savedDb = localStorage.getItem("mv_se_db_path");
    const savedDoc = localStorage.getItem("mv_se_scexd_path");
    if (savedDb && savedDoc) return;

    invoke<SceneExplorerPaths>("detect_scene_explorer_paths")
      .then((p) => {
        if (!savedDb && p.dbPath) updateDbPath(p.dbPath);
        if (!savedDoc && p.scexdPath) updateScexdPath(p.scexdPath);
      })
      .catch(() => {});
  }, []);

  const pickDbFile = async () => {
    const selected = await openDialog({
      multiple: false,
      title: "SceneExplorer の db.sqlite3 を選択",
      filters: [{ name: "SQLite DB", extensions: ["sqlite3", "db", "sqlite"] }],
    });
    if (typeof selected === "string" && selected) {
      updateDbPath(selected);
    }
  };

  const pickScexdFile = async () => {
    const selected = await openDialog({
      multiple: false,
      title: "SceneExplorer のドキュメントファイル (.scexd) を選択",
      filters: [{ name: "SceneExplorer Document", extensions: ["scexd"] }],
    });
    if (typeof selected === "string" && selected) {
      updateScexdPath(selected);
    }
  };

  const handleImport = async () => {
    setError(null);
    setResult(null);
    setBusy(true);
    try {
      const res = await invoke<SceneExplorerImportResult>(
        "import_from_scene_explorer",
        {
          dbPath: dbPath.trim(),
          scexdPath: scexdPath.trim(),
          importPlayCounts,
        }
      );
      setResult(res);
      await onImported();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="modal-panel modal-panel-sm"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-header">
          <div className="modal-title">
            <FileUp size={16} />
            SceneExplorer からタグ・再生回数をインポート
          </div>
          <button className="btn-icon" onClick={onClose} disabled={busy}>
            <X size={16} />
          </button>
        </div>

        <div className="modal-body">
          <div style={{ fontSize: 12, color: "var(--text-secondary)", lineHeight: 1.6 }}>
            SceneExplorer の <strong>db.sqlite3</strong> と{" "}
            <strong>.scexd</strong> を読み取り専用で読み込み、MediaVault
            に登録済みの動画へタグと再生回数を一括反映します。
            <br />
            <span style={{ fontSize: 11, color: "var(--text-muted)" }}>
              ※先に MediaVault 側で対象の動画フォルダを追加・スキャンしておくと一致率が上がります。フルパス一致に加え、移動済みファイルはファイル名＋サイズ一致でも自動照合します。
            </span>
          </div>

          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            <label style={{ fontSize: 12, fontWeight: 600 }}>
              1. db.sqlite3（動画ファイル一覧 DB）
            </label>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                className="input"
                style={{ flex: 1 }}
                placeholder="例: ...\AppData\Local\Ambiesoft\SceneExplorer\db.sqlite3"
                value={dbPath}
                onChange={(e) => updateDbPath(e.target.value)}
                disabled={busy}
              />
              <button className="btn" onClick={pickDbFile} disabled={busy}>
                <FolderOpen size={13} /> 選択
              </button>
            </div>
          </div>

          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            <label style={{ fontSize: 12, fontWeight: 600 }}>
              2. .scexd（タグ情報が入っているドキュメントファイル）
            </label>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                className="input"
                style={{ flex: 1 }}
                placeholder="例: ...\Documents\SceneExplorer\default.scexd"
                value={scexdPath}
                onChange={(e) => updateScexdPath(e.target.value)}
                disabled={busy}
              />
              <button className="btn" onClick={pickScexdFile} disabled={busy}>
                <FolderOpen size={13} /> 選択
              </button>
            </div>
          </div>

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
              checked={importPlayCounts}
              onChange={(e) => setImportPlayCounts(e.target.checked)}
              disabled={busy}
            />
            再生回数（opencount）も一緒に引き継ぐ
          </label>

          {error && (
            <div
              style={{
                color: "#fca5a5",
                fontSize: 12,
                background: "rgba(239,68,68,0.12)",
                border: "1px solid rgba(239,68,68,0.35)",
                padding: "8px 10px",
                borderRadius: 6,
              }}
            >
              {error}
            </div>
          )}

          {result && (
            <div
              style={{
                padding: 12,
                borderRadius: 8,
                background: "rgba(34,197,94,0.1)",
                border: "1px solid rgba(34,197,94,0.35)",
                display: "flex",
                flexDirection: "column",
                gap: 4,
                fontSize: 12,
              }}
            >
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 6,
                  color: "#86efac",
                  fontWeight: 700,
                  marginBottom: 4,
                }}
              >
                <CheckCircle2 size={15} /> インポート完了
              </div>
              <div>
                SceneExplorer 読込: 動画 {result.seFilesCount}件 / タグ {result.tagsFound}件（新規作成: {result.tagsCreated}件）/ タグ紐付け {result.seTaggedLinksCount}件
              </div>
              <div>照合できた動画: <strong>{result.matchedVideos}本</strong></div>
              <div>新規付与されたタグ紐付け: <strong>{result.tagLinksAdded}件</strong></div>
              {importPlayCounts && (
                <div>再生回数を反映した動画: {result.playCountsUpdated}本</div>
              )}
              {result.unmatchedVideos > 0 && (
                <div style={{ fontSize: 11, color: "var(--text-secondary)", marginTop: 2 }}>
                  ※MediaVault 未登録のためスキップ: {result.unmatchedVideos}本
                </div>
              )}
            </div>
          )}
        </div>

        <div className="modal-footer">
          <button className="btn" onClick={onClose} disabled={busy}>
            閉じる
          </button>
          <button
            className="btn btn-primary"
            disabled={busy || !dbPath.trim() || !scexdPath.trim()}
            onClick={handleImport}
          >
            <FileUp size={14} />
            {busy ? "インポート中..." : "インポートを実行"}
          </button>
        </div>
      </div>
    </div>
  );
};
