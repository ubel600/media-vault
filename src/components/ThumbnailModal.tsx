import React, { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Camera, Image as ImageIcon, X } from "lucide-react";
import { VideoItem, formatDuration, thumbUrl } from "../types";

interface Props {
  video: VideoItem;
  initialVersion?: number;
  onClose: () => void;
  onUpdated: (videoId: number) => void;
}

export const ThumbnailModal: React.FC<Props> = ({
  video,
  initialVersion,
  onClose,
  onUpdated,
}) => {
  const durationSec = Math.max(1, Math.floor(video.durationMs / 1000));
  const [timeSec, setTimeSec] = useState<number>(
    Math.min(durationSec, Math.round(durationSec * 0.2))
  );
  const [version, setVersion] = useState<number>(initialVersion ?? Date.now());
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const applyFromTime = async (sec: number) => {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      await invoke("set_thumbnail_from_time", {
        videoId: video.id,
        timeSec: sec,
      });
      const now = Date.now();
      setVersion(now);
      onUpdated(video.id);
      setMessage(`${formatDuration(sec * 1000)} のフレームでサムネイルを更新しました`);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const applyFromImage = async () => {
    const selected = await openDialog({
      multiple: false,
      title: "サムネイルに使用する画像ファイルを選択",
      filters: [
        {
          name: "画像ファイル",
          extensions: ["jpg", "jpeg", "png", "webp", "bmp", "gif"],
        },
      ],
    });
    if (typeof selected !== "string" || !selected) return;

    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      await invoke("set_thumbnail_from_image", {
        videoId: video.id,
        imagePath: selected,
      });
      const now = Date.now();
      setVersion(now);
      onUpdated(video.id);
      setMessage("選択した画像でサムネイルを更新しました");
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
            <ImageIcon size={16} />
            サムネイルの差し替え
          </div>
          <button className="btn-icon" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        <div className="modal-body">
          <div
            style={{
              fontSize: 12,
              color: "var(--text-secondary)",
              overflow: "hidden",
              textOverflow: "ellipsis",
              whiteSpace: "nowrap",
            }}
            title={video.filename}
          >
            {video.filename}
          </div>

          {/* 現在のサムネイルプレビュー */}
          <div
            style={{
              width: "100%",
              aspectRatio: "16 / 9",
              background: "#05070b",
              borderRadius: 8,
              overflow: "hidden",
              border: "1px solid var(--border)",
              display: "flex",
              alignItems: "center",
              justifyContent: "center",
            }}
          >
            <img
              src={thumbUrl(video.id, version)}
              alt={video.filename}
              style={{ width: "100%", height: "100%", objectFit: "contain" }}
            />
          </div>

          {/* 方法1: 動画のフレームから設定 */}
          <div
            style={{
              background: "var(--bg-panel)",
              border: "1px solid var(--border)",
              borderRadius: 8,
              padding: 12,
              display: "flex",
              flexDirection: "column",
              gap: 10,
            }}
          >
            <div style={{ fontWeight: 600, fontSize: 12 }}>
              1. 動画の再生位置（フレーム）から作成
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
              <input
                type="range"
                min={0}
                max={durationSec}
                step={1}
                value={timeSec}
                onChange={(e) => setTimeSec(Number(e.target.value))}
                style={{ flex: 1 }}
                disabled={busy}
              />
              <span
                style={{
                  fontVariantNumeric: "tabular-nums",
                  minWidth: 58,
                  textAlign: "right",
                  fontSize: 12,
                }}
              >
                {formatDuration(timeSec * 1000)}
              </span>
            </div>

            <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
              {[0.1, 0.25, 0.5, 0.75, 0.9].map((ratio) => {
                const sec = Math.round(durationSec * ratio);
                return (
                  <button
                    key={ratio}
                    className="btn btn-sm"
                    disabled={busy}
                    onClick={() => {
                      setTimeSec(sec);
                      applyFromTime(sec);
                    }}
                  >
                    {Math.round(ratio * 100)}%
                  </button>
                );
              })}
              <button
                className="btn btn-sm btn-primary"
                style={{ marginLeft: "auto" }}
                disabled={busy}
                onClick={() => applyFromTime(timeSec)}
              >
                <Camera size={12} /> この位置に設定
              </button>
            </div>
          </div>

          {/* 方法2: 画像ファイルから差し替え */}
          <div
            style={{
              background: "var(--bg-panel)",
              border: "1px solid var(--border)",
              borderRadius: 8,
              padding: 12,
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 10,
            }}
          >
            <div>
              <div style={{ fontWeight: 600, fontSize: 12 }}>
                2. 画像ファイルから差し替え
              </div>
              <div style={{ fontSize: 11, color: "var(--text-muted)", marginTop: 2 }}>
                JPG / PNG / WebP / BMP を選んで設定できます
              </div>
            </div>
            <button
              className="btn btn-primary"
              disabled={busy}
              onClick={applyFromImage}
            >
              <ImageIcon size={14} /> 画像を選択...
            </button>
          </div>

          {message && (
            <div style={{ color: "#86efac", fontSize: 12 }}>{message}</div>
          )}
          {error && (
            <div style={{ color: "#fca5a5", fontSize: 12 }}>{error}</div>
          )}
        </div>

        <div className="modal-footer">
          <span style={{ fontSize: 11, color: "var(--text-muted)" }}>
            再生ウィンドウ右上のカメラボタンでも現在の瞬間を直接設定できます
          </span>
          <button className="btn" onClick={onClose}>
            閉じる
          </button>
        </div>
      </div>
    </div>
  );
};
