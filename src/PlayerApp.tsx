import React, { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Camera,
  Check,
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  Pin,
  PinOff,
  Repeat,
  RefreshCw,
} from "lucide-react";
import {
  PLAYER_SIZE_PRESETS,
  PlayVideoPayload,
  PlayerSizeConfig,
  formatDuration,
} from "./types";

export const PlayerApp: React.FC = () => {
  const [payload, setPayload] = useState<PlayVideoPayload | null>(null);
  const [srcUrl, setSrcUrl] = useState<string>("");
  const [transcoding, setTranscoding] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [loop, setLoop] = useState(true);
  const [playbackRate, setPlaybackRate] = useState(1.0);
  const [thumbSaved, setThumbSaved] = useState(false);
  const [seekToast, setSeekToast] = useState<string | null>(null);
  const [sizeConfig, setSizeConfig] = useState<PlayerSizeConfig>({
    width: 960,
    height: 540,
    alwaysOnTop: false,
  });

  const videoRef = useRef<HTMLVideoElement | null>(null);
  const seekToastTimerRef = useRef<number | null>(null);

  const showSeekToast = useCallback((text: string) => {
    setSeekToast(text);
    if (seekToastTimerRef.current !== null) {
      window.clearTimeout(seekToastTimerRef.current);
    }
    seekToastTimerRef.current = window.setTimeout(() => {
      setSeekToast(null);
      seekToastTimerRef.current = null;
    }, 850);
  }, []);

  const seekBy = useCallback(
    (deltaSec: number) => {
      const video = videoRef.current;
      if (!video || !Number.isFinite(video.duration) || video.duration <= 0) return;
      const nextTime = Math.max(0, Math.min(video.duration, video.currentTime + deltaSec));
      video.currentTime = nextTime;
      const sign = deltaSec > 0 ? `+${deltaSec}秒` : `${deltaSec}秒`;
      showSeekToast(
        `${sign}  (${formatDuration(nextTime * 1000)} / ${formatDuration(video.duration * 1000)})`
      );
    },
    [showSeekToast]
  );

  const loadPayload = useCallback(async (next: PlayVideoPayload) => {
    setPayload(next);
    setErrorMsg(null);

    if (next.needsTranscode) {
      setSrcUrl("");
      setTranscoding(true);
      try {
        const url = await invoke<string>("transcode_video_for_playback", {
          videoId: next.video.id,
        });
        setSrcUrl(url);
      } catch (err) {
        setErrorMsg(String(err));
      } finally {
        setTranscoding(false);
      }
    } else {
      setTranscoding(false);
      setSrcUrl(next.playbackUrl);
    }
  }, []);

  useEffect(() => {
    invoke<PlayerSizeConfig>("get_player_size").then(setSizeConfig);
    invoke<PlayVideoPayload | null>("get_current_playback").then((p) => {
      if (p) loadPayload(p);
    });

    const unlistenPlay = listen<PlayVideoPayload>("player-play", (event) => {
      loadPayload(event.payload);
    });

    const unlistenSize = listen<PlayerSizeConfig>("player-size-changed", (event) => {
      setSizeConfig(event.payload);
    });

    return () => {
      unlistenPlay.then((f) => f());
      unlistenSize.then((f) => f());
    };
  }, [loadPayload]);

  useEffect(() => {
    if (videoRef.current) {
      videoRef.current.playbackRate = playbackRate;
    }
  }, [playbackRate, srcUrl]);

  const navigatePlaylist = useCallback(
    async (delta: number) => {
      if (!payload || payload.playlistIds.length <= 1) return;
      const idx = payload.playlistIds.indexOf(payload.video.id);
      if (idx === -1) return;
      const nextIdx =
        (idx + delta + payload.playlistIds.length) % payload.playlistIds.length;
      const nextId = payload.playlistIds[nextIdx];
      await invoke("open_player_window", {
        videoId: nextId,
        playlistIds: payload.playlistIds,
      });
    },
    [payload]
  );

  // キーボードショートカット
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const video = videoRef.current;
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) {
        return;
      }
      switch (e.key) {
        case " ":
          e.preventDefault();
          if (video) {
            if (video.paused) video.play().catch(() => {});
            else video.pause();
          }
          break;
        case "ArrowRight":
          e.preventDefault();
          seekBy(5);
          break;
        case "ArrowLeft":
          e.preventDefault();
          seekBy(-5);
          break;
        case "ArrowUp":
          e.preventDefault();
          if (video) video.volume = Math.min(1, video.volume + 0.1);
          break;
        case "ArrowDown":
          e.preventDefault();
          if (video) video.volume = Math.max(0, video.volume - 0.1);
          break;
        case "n":
        case "N":
          navigatePlaylist(1);
          break;
        case "p":
        case "P":
          navigatePlaylist(-1);
          break;
        case "l":
        case "L":
          setLoop((v) => !v);
          break;
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [navigatePlaylist, seekBy]);

  const handleWheel = useCallback(
    (e: React.WheelEvent<HTMLDivElement>) => {
      if (e.deltaY === 0) return;
      e.preventDefault();
      const step = e.ctrlKey ? 15 : e.shiftKey ? 1 : 5;
      // ホイール下（手前）で早送り、上（奥）で巻き戻し
      const delta = e.deltaY > 0 ? step : -step;
      seekBy(delta);
    },
    [seekBy]
  );

  const handleSizePresetChange = async (value: string) => {
    const [w, h] = value.split("x").map(Number);
    if (!w || !h) return;
    const next = { ...sizeConfig, width: w, height: h };
    setSizeConfig(next);
    await invoke("set_player_size", { config: next });
  };

  const handleToggleAlwaysOnTop = async () => {
    const next = { ...sizeConfig, alwaysOnTop: !sizeConfig.alwaysOnTop };
    setSizeConfig(next);
    await invoke("set_player_size", { config: next });
  };

  const handleFallbackTranscode = async () => {
    if (!payload) return;
    setErrorMsg(null);
    setTranscoding(true);
    try {
      const url = await invoke<string>("transcode_video_for_playback", {
        videoId: payload.video.id,
      });
      setSrcUrl(url);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setTranscoding(false);
    }
  };

  const handleCaptureThumbnail = async () => {
    if (!payload || !videoRef.current) return;
    const sec = videoRef.current.currentTime || 0;
    try {
      await invoke("set_thumbnail_from_time", {
        videoId: payload.video.id,
        timeSec: sec,
      });
      setThumbSaved(true);
      setTimeout(() => setThumbSaved(false), 1800);
    } catch {
      // ignore
    }
  };

  const aspectInfo =
    payload && payload.video.width > 0 && payload.video.height > 0
      ? `${payload.video.width}×${payload.video.height}`
      : "";

  return (
    <div className="player-root">
      {/* 上部スリム操作バー */}
      <div className="player-topbar">
        <button
          className="btn-icon"
          title="前の動画 (P)"
          onClick={() => navigatePlaylist(-1)}
          disabled={!payload || payload.playlistIds.length <= 1}
        >
          <ChevronLeft size={16} />
        </button>
        <button
          className="btn-icon"
          title="次の動画 (N)"
          onClick={() => navigatePlaylist(1)}
          disabled={!payload || payload.playlistIds.length <= 1}
        >
          <ChevronRight size={16} />
        </button>

        <div className="player-title" title={payload?.video.path}>
          {payload?.video.filename ?? "読み込み中..."}
        </div>

        {aspectInfo && <span className="player-meta-pill">{aspectInfo}</span>}
        {payload && (
          <span className="player-meta-pill" title="再生回数">
            ▶ {payload.video.playCount}回
          </span>
        )}

        <select
          className="select"
          style={{ padding: "3px 6px", fontSize: 11 }}
          value={`${sizeConfig.width}x${sizeConfig.height}`}
          onChange={(e) => handleSizePresetChange(e.target.value)}
          title="固定ウィンドウサイズを変更"
        >
          {PLAYER_SIZE_PRESETS.map((p) => (
            <option key={p.label} value={`${p.width}x${p.height}`}>
              {p.width}×{p.height}
            </option>
          ))}
        </select>

        <select
          className="select"
          style={{ padding: "3px 6px", fontSize: 11 }}
          value={String(playbackRate)}
          onChange={(e) => setPlaybackRate(Number(e.target.value))}
          title="再生速度"
        >
          <option value="0.5">0.5x</option>
          <option value="0.75">0.75x</option>
          <option value="1">1.0x</option>
          <option value="1.25">1.25x</option>
          <option value="1.5">1.5x</option>
          <option value="2">2.0x</option>
        </select>

        <button
          className="btn-icon"
          title={loop ? "ループ再生: ON (L)" : "ループ再生: OFF (L)"}
          onClick={() => setLoop((v) => !v)}
          style={{ color: loop ? "#60a5fa" : undefined }}
        >
          <Repeat size={14} />
        </button>

        <button
          className="btn-icon"
          title={sizeConfig.alwaysOnTop ? "常に最前面: ON" : "常に最前面: OFF"}
          onClick={handleToggleAlwaysOnTop}
          style={{ color: sizeConfig.alwaysOnTop ? "#60a5fa" : undefined }}
        >
          {sizeConfig.alwaysOnTop ? <Pin size={14} /> : <PinOff size={14} />}
        </button>

        {payload && (
          <button
            className="btn-icon"
            title="現在の再生位置をサムネイルに設定"
            onClick={handleCaptureThumbnail}
            style={{ color: thumbSaved ? "#4ade80" : undefined }}
          >
            {thumbSaved ? <Check size={14} /> : <Camera size={14} />}
          </button>
        )}

        {payload && (
          <button
            className="btn-icon"
            title="外部プレイヤーで開く"
            onClick={() =>
              invoke("open_external_player", { videoId: payload.video.id })
            }
          >
            <ExternalLink size={14} />
          </button>
        )}
      </div>

      {/* 固定サイズ領域（元の縦横比率を維持して再生） */}
      <div className="player-stage" onWheel={handleWheel}>
        {srcUrl && !transcoding && !errorMsg && (
          <video
            key={srcUrl}
            ref={videoRef}
            className="player-video"
            src={srcUrl}
            controls
            autoPlay
            loop={loop}
            playsInline
            onLoadedMetadata={() => {
              if (videoRef.current) {
                videoRef.current.playbackRate = playbackRate;
              }
            }}
            onError={(e) => {
              const err = e.currentTarget.error;
              const detail = err ? ` (code: ${err.code})` : "";
              const codecInfo = payload?.video.codec
                ? ` / コーデック: ${payload.video.codec}`
                : "";
              setErrorMsg(
                `この動画は直接再生できませんでした${detail}${codecInfo}。下の「FFmpeg で変換して再生」または外部プレイヤーをお試しください。`
              );
            }}
          />
        )}

        {seekToast && <div className="player-seek-toast">{seekToast}</div>}

        {transcoding && (
          <div className="player-status-overlay">
            <RefreshCw size={26} />
            <div>FFmpeg で再生用フォーマットへ高速変換中...</div>
            <div style={{ fontSize: 11, color: "var(--text-secondary)" }}>
              一度変換するとキャッシュされるため次回から瞬時に再生できます
            </div>
          </div>
        )}

        {errorMsg && !transcoding && (
          <div className="player-status-overlay">
            <div style={{ color: "#fca5a5", maxWidth: 420 }}>{errorMsg}</div>
            <div style={{ display: "flex", gap: 8 }}>
              <button className="btn btn-primary" onClick={handleFallbackTranscode}>
                FFmpeg で変換して再生
              </button>
              {payload && (
                <button
                  className="btn"
                  onClick={() =>
                    invoke("open_external_player", { videoId: payload.video.id })
                  }
                >
                  <ExternalLink size={13} /> 外部プレイヤーで開く
                </button>
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
};
