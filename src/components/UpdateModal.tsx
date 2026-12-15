import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { CheckCircle2, Download, RefreshCw, Save, X } from "lucide-react";
import { UpdateCheckResult, UpdateConfig, formatBytes } from "../types";

interface Props {
  currentVersion: string;
  initialResult: UpdateCheckResult | null;
  onClose: () => void;
  onChecked: (result: UpdateCheckResult) => void;
}

export const UpdateModal: React.FC<Props> = ({
  currentVersion,
  initialResult,
  onClose,
  onChecked,
}) => {
  const [repo, setRepo] = useState("");
  const [token, setToken] = useState("");
  const [autoCheck, setAutoCheck] = useState(true);
  const [result, setResult] = useState<UpdateCheckResult | null>(initialResult);
  const [checking, setChecking] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [savedMsg, setSavedMsg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<UpdateConfig>("get_update_config").then((cfg) => {
      setRepo(cfg.githubRepo || "");
      setToken(cfg.githubToken || "");
      setAutoCheck(cfg.autoCheck);
    });
  }, []);

  const buildConfig = (): UpdateConfig => ({
    githubRepo: repo.trim(),
    githubToken: token.trim() ? token.trim() : null,
    autoCheck,
  });

  const handleSave = async () => {
    setError(null);
    setSavedMsg(null);
    try {
      await invoke("save_update_config", { config: buildConfig() });
      setSavedMsg("設定を保存しました");
    } catch (err) {
      setError(String(err));
    }
  };

  const handleCheck = async () => {
    setError(null);
    setSavedMsg(null);
    setChecking(true);
    try {
      const cfg = buildConfig();
      await invoke("save_update_config", { config: cfg });
      const res = await invoke<UpdateCheckResult>("check_for_updates", {
        configOverride: cfg,
      });
      setResult(res);
      onChecked(res);
    } catch (err) {
      setError(String(err));
    } finally {
      setChecking(false);
    }
  };

  const handleApplyUpdate = async () => {
    if (!result?.downloadUrl) return;
    setError(null);
    setUpdating(true);
    try {
      await invoke("apply_update_and_restart", {
        downloadUrl: result.downloadUrl,
      });
    } catch (err) {
      setError(String(err));
      setUpdating(false);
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
            <Download size={16} />
            オンラインアップデート（GitHub Releases）
          </div>
          <button className="btn-icon" onClick={onClose} disabled={updating}>
            <X size={16} />
          </button>
        </div>

        <div className="modal-body">
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              padding: "8px 12px",
              background: "var(--bg-panel)",
              borderRadius: 8,
              border: "1px solid var(--border)",
            }}
          >
            <span style={{ color: "var(--text-secondary)" }}>現在のバージョン</span>
            <strong>v{currentVersion}</strong>
          </div>

          <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
            <label style={{ fontSize: 12, fontWeight: 600 }}>
              GitHub リポジトリ（ユーザー名/リポジトリ名）
            </label>
            <input
              className="input"
              placeholder="例: yourname/media-vault"
              value={repo}
              onChange={(e) => setRepo(e.target.value)}
              disabled={checking || updating}
            />

            <label style={{ fontSize: 12, fontWeight: 600, marginTop: 4 }}>
              GitHub トークン（任意・プライベートリポジトリの場合のみ）
            </label>
            <input
              className="input"
              type="password"
              placeholder="公開リポジトリなら空欄でOK"
              value={token}
              onChange={(e) => setToken(e.target.value)}
              disabled={checking || updating}
            />

            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: 6,
                fontSize: 12,
                color: "var(--text-secondary)",
                cursor: "pointer",
                marginTop: 2,
              }}
            >
              <input
                type="checkbox"
                checked={autoCheck}
                onChange={(e) => setAutoCheck(e.target.checked)}
                disabled={updating}
              />
              アプリ起動時に自動で更新を確認する
            </label>

            <div style={{ display: "flex", gap: 8, marginTop: 4 }}>
              <button
                className="btn"
                onClick={handleSave}
                disabled={checking || updating}
              >
                <Save size={13} /> 設定を保存
              </button>
              <button
                className="btn btn-primary"
                style={{ flex: 1 }}
                onClick={handleCheck}
                disabled={checking || updating || !repo.trim()}
              >
                <RefreshCw size={13} />
                {checking ? "確認中..." : "今すぐ更新を確認"}
              </button>
            </div>
          </div>

          {savedMsg && (
            <div style={{ color: "#86efac", fontSize: 12 }}>{savedMsg}</div>
          )}
          {error && (
            <div
              style={{
                color: "#fca5a5",
                fontSize: 12,
                background: "rgba(239,68,68,0.12)",
                border: "1px solid rgba(239,68,68,0.35)",
                padding: "8px 10px",
                borderRadius: 6,
                wordBreak: "break-word",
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
                background: result.updateAvailable
                  ? "rgba(59,130,246,0.12)"
                  : "rgba(34,197,94,0.1)",
                border: result.updateAvailable
                  ? "1px solid rgba(59,130,246,0.4)"
                  : "1px solid rgba(34,197,94,0.35)",
                display: "flex",
                flexDirection: "column",
                gap: 8,
              }}
            >
              {result.updateAvailable ? (
                <>
                  <div style={{ fontWeight: 700, color: "#93c5fd", fontSize: 13 }}>
                    新しいバージョン {result.latestVersion} が利用可能です！
                  </div>
                  {result.assetName && (
                    <div style={{ fontSize: 11, color: "var(--text-secondary)" }}>
                      対象ファイル: {result.assetName}（
                      {formatBytes(result.assetSize)}）
                    </div>
                  )}
                  {result.releaseNotes && (
                    <pre
                      style={{
                        whiteSpace: "pre-wrap",
                        fontFamily: "inherit",
                        fontSize: 11,
                        color: "var(--text-primary)",
                        background: "rgba(0,0,0,0.25)",
                        padding: 8,
                        borderRadius: 6,
                        maxHeight: 140,
                        overflowY: "auto",
                      }}
                    >
                      {result.releaseNotes}
                    </pre>
                  )}
                  <button
                    className="btn btn-primary"
                    onClick={handleApplyUpdate}
                    disabled={updating || !result.downloadUrl}
                  >
                    <Download size={14} />
                    {updating
                      ? "ダウンロード・差し替え中（完了後に自動再起動します）..."
                      : "今すぐダウンロードして自動アップデート"}
                  </button>
                  {!result.downloadUrl && (
                    <div style={{ fontSize: 11, color: "#fca5a5" }}>
                      このリリースには .exe ファイルが添付されていません。
                    </div>
                  )}
                </>
              ) : (
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 8,
                    color: "#86efac",
                    fontWeight: 600,
                  }}
                >
                  <CheckCircle2 size={16} />
                  最新バージョンです（最新: {result.latestVersion}）
                </div>
              )}
            </div>
          )}
        </div>

        <div className="modal-footer">
          <span style={{ fontSize: 11, color: "var(--text-muted)" }}>
            EXE を自動差し替えして再起動します（データやタグは維持されます）
          </span>
          <button className="btn" onClick={onClose} disabled={updating}>
            閉じる
          </button>
        </div>
      </div>
    </div>
  );
};
