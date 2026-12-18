import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Camera,
  Check,
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  Pause,
  Pin,
  PinOff,
  Play,
  Repeat,
  RefreshCw,
  Tag,
  Volume2,
  VolumeX,
} from "lucide-react";
import {
  PLAYER_SIZE_PRESETS,
  PlayVideoPayload,
  PlayerSizeConfig,
  TAG_COLORS,
  TagItem,
  formatDuration,
} from "./types";
import { buildRealtimeStreamUrl, isRealtimeStreamUrl } from "./utils/realtimeStream";
import { calcWheelSeekStep } from "./utils/wheelSeek";

export const PlayerApp: React.FC = () => {
  const [payload, setPayload] = useState<PlayVideoPayload | null>(null);
  const [srcUrl, setSrcUrl] = useState<string>("");
  const [transcoding, setTranscoding] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [loop, setLoop] = useState(false);
  const [playbackRate, setPlaybackRate] = useState(1.0);
  const [thumbSaved, setThumbSaved] = useState(false);
  const [seekToast, setSeekToast] = useState<string | null>(null);
  const [hoverSeekHint, setHoverSeekHint] = useState<string | null>(null);
  const [isPlaying, setIsPlaying] = useState(false);
  const [currentTime, setCurrentTime] = useState(0);
  const [duration, setDuration] = useState(0);
  const [volume, setVolume] = useState(1.0);
  const [muted, setMuted] = useState(false);
  const [allTags, setAllTags] = useState<TagItem[]>([]);
  const [videoTagIds, setVideoTagIds] = useState<number[]>([]);
  const [showTagBar, setShowTagBar] = useState<boolean>(() => {
    const saved = localStorage.getItem("mv_player_show_tags");
    return saved === null ? true : saved === "1";
  });
  const [newTagInput, setNewTagInput] = useState("");
  const [tagBusy, setTagBusy] = useState(false);
  const [sizeConfig, setSizeConfig] = useState<PlayerSizeConfig>({
    width: 960,
    height: 540,
    alwaysOnTop: false,
  });

  const videoRef = useRef<HTMLVideoElement | null>(null);
  const seekBarRef = useRef<HTMLDivElement | null>(null);
  const draggingSeekRef = useRef(false);
  const seekToastTimerRef = useRef<number | null>(null);
  const pendingStartSecRef = useRef<number | null>(null);
  const currentSrcUrlRef = useRef<string>("");
  const baseUrlRef = useRef<string>("");
  const streamOffsetRef = useRef<number>(0);
  const streamSeekTimerRef = useRef<number | null>(null);
  const streamSeekTargetRef = useRef<number | null>(null);
  const payloadRef = useRef<PlayVideoPayload | null>(null);
  payloadRef.current = payload;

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

  const seekRealtimeStreamTo = useCallback((baseUrl: string, targetSec: number) => {
    const clamped = Math.max(0, targetSec);
    streamOffsetRef.current = clamped;
    setCurrentTime(clamped);
    const nextUrl = buildRealtimeStreamUrl(baseUrl, clamped, Date.now());
    currentSrcUrlRef.current = nextUrl;
    setSrcUrl(nextUrl);
  }, []);

  const getEffectiveDuration = useCallback((): number => {
    if (isRealtimeStreamUrl(baseUrlRef.current)) {
      const ms = payloadRef.current?.video.durationMs ?? 0;
      return ms > 0 ? ms / 1000 : 0;
    }
    const v = videoRef.current;
    return v && Number.isFinite(v.duration) && v.duration > 0 ? v.duration : 0;
  }, []);

  const seekBy = useCallback(
    (deltaSec: number, labelPrefix?: string) => {
      const isStream = isRealtimeStreamUrl(baseUrlRef.current);
      const totalDur = getEffectiveDuration();
      const video = videoRef.current;
      if (totalDur <= 0) return;

      const basePos = isStream
        ? streamSeekTargetRef.current ??
          streamOffsetRef.current + (video ? video.currentTime || 0 : 0)
        : video
        ? video.currentTime
        : 0;
      const nextTime = Math.max(0, Math.min(totalDur - (isStream ? 0.5 : 0), basePos + deltaSec));

      if (isStream) {
        streamSeekTargetRef.current = nextTime;
        setCurrentTime(nextTime);
        if (streamSeekTimerRef.current !== null) {
          window.clearTimeout(streamSeekTimerRef.current);
        }
        const base = baseUrlRef.current;
        streamSeekTimerRef.current = window.setTimeout(() => {
          streamSeekTimerRef.current = null;
          const target = streamSeekTargetRef.current;
          streamSeekTargetRef.current = null;
          if (target !== null) {
            seekRealtimeStreamTo(base, target);
          }
        }, 220);
      } else if (video) {
        video.currentTime = nextTime;
      }

      const secSign = deltaSec > 0 ? `+${deltaSec}秒` : `${deltaSec}秒`;
      const label = labelPrefix ? `${labelPrefix} (${secSign})` : secSign;
      showSeekToast(
        `${label}  (${formatDuration(nextTime * 1000)} / ${formatDuration(totalDur * 1000)})`
      );
    },
    [getEffectiveDuration, seekRealtimeStreamTo, showSeekToast]
  );

  const loadPayload = useCallback(async (next: PlayVideoPayload) => {
    if (streamSeekTimerRef.current !== null) {
      window.clearTimeout(streamSeekTimerRef.current);
      streamSeekTimerRef.current = null;
    }
    streamSeekTargetRef.current = null;

    setPayload(next);
    setVideoTagIds(next.video.tags ?? []);
    setErrorMsg(null);

    const startSec =
      typeof next.startSeconds === "number" && Number.isFinite(next.startSeconds)
        ? next.startSeconds
        : null;

    if (next.needsTranscode) {
      pendingStartSecRef.current = startSec;
      baseUrlRef.current = "";
      streamOffsetRef.current = 0;
      currentSrcUrlRef.current = "";
      setSrcUrl("");
      setTranscoding(true);
      try {
        const url = await invoke<string>("transcode_video_for_playback", {
          videoId: next.video.id,
        });
        baseUrlRef.current = url;
        currentSrcUrlRef.current = url;
        setSrcUrl(url);
      } catch (err) {
        setErrorMsg(String(err));
      } finally {
        setTranscoding(false);
      }
    } else if (isRealtimeStreamUrl(next.playbackUrl)) {
      setTranscoding(false);
      baseUrlRef.current = next.playbackUrl;
      const totalDur = next.video.durationMs > 0 ? next.video.durationMs / 1000 : 0;
      const target =
        startSec !== null
          ? totalDur > 0
            ? Math.max(0, Math.min(totalDur - 0.5, startSec))
            : Math.max(0, startSec)
          : 0;
      streamOffsetRef.current = target;
      pendingStartSecRef.current = null;
      setDuration(totalDur);
      setCurrentTime(target);
      const url = buildRealtimeStreamUrl(next.playbackUrl, target, Date.now());
      currentSrcUrlRef.current = url;
      setSrcUrl(url);
    } else {
      setTranscoding(false);
      const isSameVideo = next.playbackUrl === baseUrlRef.current;
      baseUrlRef.current = next.playbackUrl;
      streamOffsetRef.current = 0;
      if (isSameVideo && videoRef.current && videoRef.current.readyState >= 1) {
        const dur = videoRef.current.duration || 0;
        const target =
          startSec !== null
            ? dur > 0
              ? Math.max(0, Math.min(dur - 0.1, startSec))
              : Math.max(0, startSec)
            : 0;
        videoRef.current.currentTime = target;
        setCurrentTime(target);
        videoRef.current.play().catch(() => {});
        pendingStartSecRef.current = null;
      } else {
        const validStart = startSec !== null && startSec > 0 ? startSec : null;
        pendingStartSecRef.current = validStart;
        const nextSrc =
          validStart !== null
            ? `${next.playbackUrl}#t=${validStart.toFixed(2)}`
            : next.playbackUrl;
        currentSrcUrlRef.current = nextSrc;
        setSrcUrl(nextSrc);
      }
    }
  }, []);

  const sortedTags = useMemo(
    () =>
      [...allTags].sort((a, b) =>
        a.name.localeCompare(b.name, "ja", { numeric: true, sensitivity: "base" })
      ),
    [allTags]
  );

  const loadTags = useCallback(async () => {
    try {
      const list = await invoke<TagItem[]>("list_tags");
      setAllTags(list);
    } catch {
      // ignore
    }
  }, []);

  useEffect(() => {
    loadTags();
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

    const unlistenTags = listen("tags-updated", () => {
      loadTags();
    });

    return () => {
      unlistenPlay.then((f) => f());
      unlistenSize.then((f) => f());
      unlistenTags.then((f) => f());
    };
  }, [loadPayload, loadTags]);

  const handleToggleTag = async (tagId: number) => {
    if (!payload || tagBusy) return;
    setTagBusy(true);
    const has = videoTagIds.includes(tagId);
    try {
      if (has) {
        await invoke("remove_tags", {
          videoIds: [payload.video.id],
          tagIds: [tagId],
        });
        setVideoTagIds((prev) => prev.filter((id) => id !== tagId));
      } else {
        await invoke("assign_tags", {
          videoIds: [payload.video.id],
          tagIds: [tagId],
        });
        setVideoTagIds((prev) => (prev.includes(tagId) ? prev : [...prev, tagId]));
      }
      await loadTags();
    } finally {
      setTagBusy(false);
    }
  };

  const handleQuickAddTag = async (e: React.FormEvent) => {
    e.preventDefault();
    const name = newTagInput.trim();
    if (!name || !payload || tagBusy) return;
    setTagBusy(true);
    try {
      const existing = allTags.find(
        (t) => t.name.toLowerCase() === name.toLowerCase()
      );
      if (existing) {
        if (!videoTagIds.includes(existing.id)) {
          await invoke("assign_tags", {
            videoIds: [payload.video.id],
            tagIds: [existing.id],
          });
          setVideoTagIds((prev) => [...prev, existing.id]);
        }
      } else {
        const color = TAG_COLORS[allTags.length % TAG_COLORS.length];
        const created = await invoke<TagItem>("create_tag", { name, color });
        await invoke("assign_tags", {
          videoIds: [payload.video.id],
          tagIds: [created.id],
        });
        setVideoTagIds((prev) => [...prev, created.id]);
      }
      setNewTagInput("");
      await loadTags();
    } finally {
      setTagBusy(false);
    }
  };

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
          seekBy(10);
          break;
        case "ArrowLeft":
          e.preventDefault();
          seekBy(-10);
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

  const handleStageMouseMove = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      const totalDur = getEffectiveDuration();
      if (totalDur <= 0) {
        setHoverSeekHint(null);
        return;
      }
      const step = calcWheelSeekStep(
        e.clientX,
        e.clientY,
        e.currentTarget.getBoundingClientRect(),
        totalDur,
        e.shiftKey
      );
      setHoverSeekHint((prev) => (prev === step.hoverLabel ? prev : step.hoverLabel));
    },
    [getEffectiveDuration]
  );

  const handleWheel = useCallback(
    (e: React.WheelEvent<HTMLDivElement>) => {
      if (e.deltaY === 0) return;
      e.preventDefault();
      const totalDur = getEffectiveDuration();
      if (totalDur <= 0) return;
      const dir = e.deltaY > 0 ? 1 : -1;
      const step = calcWheelSeekStep(
        e.clientX,
        e.clientY,
        e.currentTarget.getBoundingClientRect(),
        totalDur,
        e.shiftKey
      );
      setHoverSeekHint(step.hoverLabel);
      const prefix =
        step.percent !== null ? (dir > 0 ? `+${step.percent}%` : `-${step.percent}%`) : undefined;
      seekBy(dir * step.seconds, prefix);
    },
    [getEffectiveDuration, seekBy]
  );

  // マウスドラッグでリサイズしたサイズを自動記憶（次回起動時や動画切替時も維持）
  const alwaysOnTopRef = useRef(sizeConfig.alwaysOnTop);
  useEffect(() => {
    alwaysOnTopRef.current = sizeConfig.alwaysOnTop;
  }, [sizeConfig.alwaysOnTop]);

  useEffect(() => {
    let timer: number | null = null;
    const onResize = () => {
      if (timer !== null) window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        const w = Math.round(window.innerWidth);
        const h = Math.round(window.innerHeight);
        if (w >= 360 && h >= 240) {
          const next: PlayerSizeConfig = {
            width: w,
            height: h,
            alwaysOnTop: alwaysOnTopRef.current,
          };
          setSizeConfig(next);
          invoke("save_player_size_only", { config: next }).catch(() => {});
        }
      }, 350);
    };
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      if (timer !== null) window.clearTimeout(timer);
    };
  }, []);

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
      const rawUrl = await invoke<string>("transcode_video_for_playback", {
        videoId: payload.video.id,
      });
      const url = `${rawUrl}?v=${Date.now()}`;
      baseUrlRef.current = url;
      streamOffsetRef.current = 0;
      currentSrcUrlRef.current = url;
      setSrcUrl(url);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setTranscoding(false);
    }
  };

  const handleCaptureThumbnail = async () => {
    if (!payload || !videoRef.current) return;
    const rawSec = videoRef.current.currentTime || 0;
    const sec = isRealtimeStreamUrl(baseUrlRef.current)
      ? streamOffsetRef.current + rawSec
      : rawSec;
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

  const seekToClientX = useCallback(
    (clientX: number, commitRealtime: boolean) => {
      const bar = seekBarRef.current;
      if (!bar) return;
      const rect = bar.getBoundingClientRect();
      if (rect.width <= 0) return;
      const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));

      if (isRealtimeStreamUrl(baseUrlRef.current)) {
        const totalDur = getEffectiveDuration();
        if (totalDur <= 0) return;
        const next = Math.max(0, Math.min(totalDur - 0.5, ratio * totalDur));
        setCurrentTime(next);
        if (commitRealtime) {
          seekRealtimeStreamTo(baseUrlRef.current, next);
        }
        return;
      }

      const video = videoRef.current;
      if (!video || !Number.isFinite(video.duration) || video.duration <= 0) return;
      const next = ratio * video.duration;
      video.currentTime = next;
      setCurrentTime(next);
    },
    [getEffectiveDuration, seekRealtimeStreamTo]
  );

  const handleSeekMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    e.preventDefault();
    draggingSeekRef.current = true;
    seekToClientX(e.clientX, false);

    const onMove = (ev: MouseEvent) => {
      if (draggingSeekRef.current) seekToClientX(ev.clientX, false);
    };
    const onUp = (ev: MouseEvent) => {
      draggingSeekRef.current = false;
      seekToClientX(ev.clientX, true);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const togglePlayPause = () => {
    const video = videoRef.current;
    if (!video) return;
    if (video.paused) video.play().catch(() => {});
    else video.pause();
  };

  const progressPercent =
    duration > 0 ? Math.max(0, Math.min(100, (currentTime / duration) * 100)) : 0;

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
          {!PLAYER_SIZE_PRESETS.some(
            (p) => p.width === sizeConfig.width && p.height === sizeConfig.height
          ) && (
            <option value={`${sizeConfig.width}x${sizeConfig.height}`}>
              {sizeConfig.width}×{sizeConfig.height}
            </option>
          )}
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
          title={showTagBar ? "タグバーを隠す" : "タグバーを表示"}
          onClick={() => {
            setShowTagBar((v) => {
              const next = !v;
              localStorage.setItem("mv_player_show_tags", next ? "1" : "0");
              return next;
            });
          }}
          style={{ color: showTagBar ? "#60a5fa" : undefined }}
        >
          <Tag size={14} />
        </button>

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
      <div
        className="player-stage"
        onWheel={handleWheel}
        onMouseMove={handleStageMouseMove}
        onMouseLeave={() => setHoverSeekHint(null)}
      >
        {srcUrl && !transcoding && !errorMsg && (
          <video
            key={srcUrl}
            ref={videoRef}
            className="player-video"
            src={srcUrl}
            autoPlay
            loop={loop}
            playsInline
            onClick={togglePlayPause}
            onLoadedMetadata={() => {
              if (videoRef.current) {
                videoRef.current.playbackRate = playbackRate;
                videoRef.current.volume = volume;
                videoRef.current.muted = muted;
                if (isRealtimeStreamUrl(baseUrlRef.current)) {
                  const totalDur = getEffectiveDuration();
                  setDuration(totalDur);
                  setCurrentTime(streamOffsetRef.current);
                  return;
                }
                const dur = videoRef.current.duration || 0;
                setDuration(dur);
                if (pendingStartSecRef.current !== null) {
                  const target =
                    dur > 0
                      ? Math.max(0, Math.min(dur - 0.1, pendingStartSecRef.current))
                      : Math.max(0, pendingStartSecRef.current);
                  videoRef.current.currentTime = target;
                  setCurrentTime(target);
                  if (Math.abs(videoRef.current.currentTime - target) < 1.5) {
                    pendingStartSecRef.current = null;
                  }
                } else {
                  setCurrentTime(videoRef.current.currentTime || 0);
                }
              }
            }}
            onCanPlay={() => {
              if (
                videoRef.current &&
                !isRealtimeStreamUrl(baseUrlRef.current) &&
                pendingStartSecRef.current !== null
              ) {
                const dur = videoRef.current.duration || 0;
                const target =
                  dur > 0
                    ? Math.max(0, Math.min(dur - 0.1, pendingStartSecRef.current))
                    : Math.max(0, pendingStartSecRef.current);
                if (Math.abs(videoRef.current.currentTime - target) >= 1.0) {
                  videoRef.current.currentTime = target;
                  setCurrentTime(target);
                }
                pendingStartSecRef.current = null;
              }
            }}
            onTimeUpdate={() => {
              if (
                videoRef.current &&
                !draggingSeekRef.current &&
                streamSeekTargetRef.current === null
              ) {
                const t = videoRef.current.currentTime || 0;
                setCurrentTime(
                  isRealtimeStreamUrl(baseUrlRef.current)
                    ? streamOffsetRef.current + t
                    : t
                );
              }
            }}
            onPlay={() => setIsPlaying(true)}
            onPause={() => setIsPlaying(false)}
            onVolumeChange={() => {
              if (videoRef.current) {
                setVolume(videoRef.current.volume);
                setMuted(videoRef.current.muted);
              }
            }}
            onError={(e) => {
              // 直接再生 (/video/<id>) が失敗した場合（HEVC 等の非対応コーデック）はリアルタイム WebM ストリームへ自動切替
              if (baseUrlRef.current.includes("/video/")) {
                const fallbackBase = baseUrlRef.current.replace("/video/", "/stream/");
                baseUrlRef.current = fallbackBase;
                const startSec = pendingStartSecRef.current ?? 0;
                pendingStartSecRef.current = null;
                setDuration(getEffectiveDuration());
                seekRealtimeStreamTo(fallbackBase, startSec);
                return;
              }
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

        {seekToast ? (
          <div className="player-seek-toast">{seekToast}</div>
        ) : hoverSeekHint && !transcoding && !errorMsg ? (
          <div className="player-seek-toast" style={{ opacity: 0.82 }}>
            ホイール: {hoverSeekHint}
          </div>
        ) : null}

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

      {/* 下部 極太シークバー＋コントロール */}
      <div className="player-controls">
        <div
          ref={seekBarRef}
          className="player-seek-hitarea"
          onMouseDown={handleSeekMouseDown}
          title="クリックまたはドラッグで再生位置を移動"
        >
          <div className="player-seek-track">
            <div
              className="player-seek-fill"
              style={{ width: `${progressPercent}%` }}
            />
          </div>
          <div
            className="player-seek-thumb"
            style={{ left: `${progressPercent}%` }}
          />
        </div>

        <div className="player-controls-row">
          <button
            className="btn-icon"
            onClick={togglePlayPause}
            title="再生 / 一時停止 (Space)"
          >
            {isPlaying ? <Pause size={15} /> : <Play size={15} fill="currentColor" />}
          </button>

          <span>
            {formatDuration(currentTime * 1000)} / {formatDuration(duration * 1000)}
          </span>

          <div
            style={{
              marginLeft: "auto",
              display: "flex",
              alignItems: "center",
              gap: 6,
            }}
          >
            <button
              className="btn-icon"
              onClick={() => {
                if (videoRef.current) {
                  videoRef.current.muted = !videoRef.current.muted;
                }
              }}
              title="ミュート切替"
            >
              {muted || volume === 0 ? <VolumeX size={15} /> : <Volume2 size={15} />}
            </button>
            <input
              type="range"
              min={0}
              max={1}
              step={0.05}
              value={muted ? 0 : volume}
              onChange={(e) => {
                const v = Number(e.target.value);
                setVolume(v);
                setMuted(v === 0);
                if (videoRef.current) {
                  videoRef.current.volume = v;
                  videoRef.current.muted = v === 0;
                }
              }}
              style={{ width: 84 }}
              title="音量"
            />
          </div>
        </div>
      </div>

      {/* 下部 タグバー（1クリックで即付与・解除） */}
      {showTagBar && payload && (
        <div className="player-tag-bar">
          <form onSubmit={handleQuickAddTag} style={{ display: "inline-flex" }}>
            <input
              className="input player-tag-input"
              placeholder="+ タグ追加 (Enter)"
              value={newTagInput}
              onChange={(e) => setNewTagInput(e.target.value)}
              disabled={tagBusy}
            />
          </form>
          {sortedTags.map((tag) => {
            const active = videoTagIds.includes(tag.id);
            return (
              <button
                key={tag.id}
                type="button"
                className={`sidebar-tag-chip ${active ? "active" : ""}`}
                style={
                  active
                    ? { borderColor: tag.color, background: `${tag.color}33` }
                    : undefined
                }
                onClick={() => handleToggleTag(tag.id)}
                disabled={tagBusy}
                title={active ? "クリックで解除" : "クリックで付与"}
              >
                <span
                  className="tag-dot"
                  style={{ background: tag.color, width: 7, height: 7 }}
                />
                <span>{tag.name}</span>
                {active && <Check size={11} />}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
};
