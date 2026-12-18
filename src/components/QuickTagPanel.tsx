import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, ExternalLink, Pause, Play, Plus, Search, Sparkles, Tag, Volume2, VolumeX, X } from "lucide-react";
import { TAG_COLORS, TagItem, TagSuggestion, VideoItem, formatDuration, thumbUrl } from "../types";
import { buildRealtimeStreamUrl, isRealtimeStreamUrl } from "../utils/realtimeStream";
import { calcWheelSeekStep } from "../utils/wheelSeek";

interface Props {
  tags: TagItem[];
  selectedVideos: VideoItem[];
  thumbVersions: Record<number, number>;
  width: number;
  search: string;
  onSearchChange: (val: string) => void;
  inlinePlaying: {
    video: VideoItem;
    url: string;
    startSeconds?: number;
    seekNonce: number;
  } | null;
  onStopInlinePlay: () => void;
  onOpenWindowPlay: (video: VideoItem, startSeconds?: number) => void;
  onClose: () => void;
  onChanged: () => Promise<void>;
}

export const QuickTagPanel: React.FC<Props> = ({
  tags,
  selectedVideos,
  thumbVersions,
  width,
  search,
  onSearchChange,
  inlinePlaying,
  onStopInlinePlay,
  onOpenWindowPlay,
  onClose,
  onChanged,
}) => {
  const [input, setInput] = useState("");
  const [busyTagId, setBusyTagId] = useState<number | null>(null);
  const [creating, setCreating] = useState(false);
  const [suggestions, setSuggestions] = useState<TagSuggestion[]>([]);
  const [seekToast, setSeekToast] = useState<string | null>(null);
  const [hoverSeekHint, setHoverSeekHint] = useState<string | null>(null);
  const [isPlaying, setIsPlaying] = useState(false);
  const [currentTime, setCurrentTime] = useState(0);
  const [duration, setDuration] = useState(0);
  const [volume, setVolume] = useState(1.0);
  const [muted, setMuted] = useState(false);
  const [playerHeight, setPlayerHeight] = useState<number>(() => {
    const n = Number(localStorage.getItem("mv_mini_player_height"));
    return Number.isFinite(n) && n >= 110 && n <= 600 ? n : 190;
  });
  const [draggingHeight, setDraggingHeight] = useState(false);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const seekBarRef = useRef<HTMLDivElement | null>(null);
  const draggingSeekRef = useRef(false);
  const seekToastTimerRef = useRef<number | null>(null);
  const pendingStartSecRef = useRef<number | null>(null);
  const prevUrlRef = useRef<string | null>(null);
  const streamOffsetRef = useRef<number>(0);
  const wheelSeekTimerRef = useRef<number | null>(null);
  const wheelTargetSecRef = useRef<number | null>(null);
  const [effectiveSrc, setEffectiveSrc] = useState<string>("");
  const effectiveBaseUrlRef = useRef<string>("");

  const startResizePlayerHeight = (e: React.MouseEvent) => {
    e.preventDefault();
    const startY = e.clientY;
    const initial = playerHeight;
    setDraggingHeight(true);

    const onMove = (ev: MouseEvent) => {
      const dy = startY - ev.clientY;
      const next = Math.max(110, Math.min(600, initial + dy));
      setPlayerHeight(next);
    };

    const onUp = (ev: MouseEvent) => {
      const dy = startY - ev.clientY;
      const next = Math.max(110, Math.min(600, initial + dy));
      localStorage.setItem("mv_mini_player_height", String(next));
      setDraggingHeight(false);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const seekRealtimeStreamTo = useCallback((baseUrl: string, targetSec: number) => {
    const clamped = Math.max(0, targetSec);
    streamOffsetRef.current = clamped;
    setCurrentTime(clamped);
    setEffectiveSrc(buildRealtimeStreamUrl(baseUrl, clamped, Date.now()));
  }, []);

  useEffect(() => {
    if (wheelSeekTimerRef.current !== null) {
      window.clearTimeout(wheelSeekTimerRef.current);
      wheelSeekTimerRef.current = null;
    }
    wheelTargetSecRef.current = null;

    const url = inlinePlaying?.url ?? null;
    const startSec = inlinePlaying?.startSeconds;
    const isSameUrl = url !== null && url === prevUrlRef.current;
    prevUrlRef.current = url;

    if (!url || !inlinePlaying) {
      streamOffsetRef.current = 0;
      pendingStartSecRef.current = null;
      effectiveBaseUrlRef.current = "";
      setEffectiveSrc("");
      setCurrentTime(0);
      setDuration(0);
      setIsPlaying(false);
      return;
    }

    effectiveBaseUrlRef.current = url;

    if (isRealtimeStreamUrl(url)) {
      const totalDur = inlinePlaying.video.durationMs > 0 ? inlinePlaying.video.durationMs / 1000 : 0;
      const target =
        typeof startSec === "number" && Number.isFinite(startSec)
          ? totalDur > 0
            ? Math.max(0, Math.min(totalDur - 0.5, startSec))
            : Math.max(0, startSec)
          : 0;
      streamOffsetRef.current = target;
      pendingStartSecRef.current = null;
      setDuration(totalDur);
      setCurrentTime(target);
      setIsPlaying(false);
      setEffectiveSrc(buildRealtimeStreamUrl(url, target, inlinePlaying.seekNonce));
      return;
    }

    streamOffsetRef.current = 0;

    if (isSameUrl && videoRef.current && videoRef.current.readyState >= 1) {
      if (typeof startSec === "number" && Number.isFinite(startSec)) {
        const dur = videoRef.current.duration || 0;
        const clamped = dur > 0 ? Math.max(0, Math.min(dur - 0.1, startSec)) : Math.max(0, startSec);
        videoRef.current.currentTime = clamped;
        setCurrentTime(clamped);
        videoRef.current.play().catch(() => {});
      }
      pendingStartSecRef.current = null;
      return;
    }

    const validStart =
      typeof startSec === "number" && Number.isFinite(startSec) && startSec > 0 ? startSec : null;
    pendingStartSecRef.current = validStart;
    // HTML5 Media Fragment (#t=秒数) も併用して確実に途中位置から再生開始する
    const nextSrc = validStart !== null ? `${url}#t=${validStart.toFixed(2)}` : url;
    setEffectiveSrc(nextSrc);
    setCurrentTime(validStart ?? 0);
    setDuration(0);
    setIsPlaying(false);
  }, [inlinePlaying?.url, inlinePlaying?.seekNonce, inlinePlaying?.startSeconds, inlinePlaying?.video.durationMs]);

  const calcRatioFromClientX = useCallback((clientX: number): number | null => {
    const bar = seekBarRef.current;
    if (!bar) return null;
    const rect = bar.getBoundingClientRect();
    if (rect.width <= 0) return null;
    return Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
  }, []);

  const seekToClientX = useCallback(
    (clientX: number, commitRealtime: boolean) => {
      const ratio = calcRatioFromClientX(clientX);
      if (ratio === null) return;
      const isStream = isRealtimeStreamUrl(effectiveBaseUrlRef.current);
      if (isStream && inlinePlaying) {
        const totalDur = duration > 0 ? duration : inlinePlaying.video.durationMs / 1000;
        if (totalDur <= 0) return;
        const next = Math.max(0, Math.min(totalDur - 0.5, ratio * totalDur));
        setCurrentTime(next);
        if (commitRealtime) {
          seekRealtimeStreamTo(effectiveBaseUrlRef.current, next);
        }
        return;
      }
      const video = videoRef.current;
      if (!video || !Number.isFinite(video.duration) || video.duration <= 0) return;
      const next = ratio * video.duration;
      video.currentTime = next;
      setCurrentTime(next);
    },
    [calcRatioFromClientX, duration, inlinePlaying, seekRealtimeStreamTo]
  );

  const handleMiniSeekMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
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

  const toggleMiniPlayPause = () => {
    const video = videoRef.current;
    if (!video) return;
    if (video.paused) video.play().catch(() => {});
    else video.pause();
  };

  const miniProgressPercent =
    duration > 0 ? Math.max(0, Math.min(100, (currentTime / duration) * 100)) : 0;

  const handleMiniStageMouseMove = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      if (!inlinePlaying) return;
      const isStream = isRealtimeStreamUrl(effectiveBaseUrlRef.current);
      const video = videoRef.current;
      const totalDur = isStream
        ? duration > 0
          ? duration
          : inlinePlaying.video.durationMs / 1000
        : video && Number.isFinite(video.duration)
        ? video.duration
        : duration;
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
    [duration, inlinePlaying]
  );

  const handleMiniWheel = useCallback(
    (e: React.WheelEvent<HTMLDivElement>) => {
      if (e.deltaY === 0 || !inlinePlaying) return;
      const isStream = isRealtimeStreamUrl(effectiveBaseUrlRef.current);
      const video = videoRef.current;
      const totalDur = isStream
        ? duration > 0
          ? duration
          : inlinePlaying.video.durationMs / 1000
        : video && Number.isFinite(video.duration)
        ? video.duration
        : 0;
      if (totalDur <= 0) return;
      e.preventDefault();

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
        step.percent !== null ? (dir > 0 ? `+${step.percent}%` : `-${step.percent}%`) : "";

      const delta = dir * step.seconds;
      const basePos = isStream
        ? wheelTargetSecRef.current ??
          streamOffsetRef.current + (video ? video.currentTime || 0 : 0)
        : video
        ? video.currentTime
        : 0;
      const nextTime = Math.max(0, Math.min(totalDur - (isStream ? 0.5 : 0), basePos + delta));

      if (isStream) {
        wheelTargetSecRef.current = nextTime;
        setCurrentTime(nextTime);
        if (wheelSeekTimerRef.current !== null) {
          window.clearTimeout(wheelSeekTimerRef.current);
        }
        const baseUrl = effectiveBaseUrlRef.current;
        wheelSeekTimerRef.current = window.setTimeout(() => {
          wheelSeekTimerRef.current = null;
          const target = wheelTargetSecRef.current;
          wheelTargetSecRef.current = null;
          if (target !== null) {
            seekRealtimeStreamTo(baseUrl, target);
          }
        }, 220);
      } else if (video) {
        video.currentTime = nextTime;
      }

      const secSign = delta > 0 ? `+${delta}秒` : `${delta}秒`;
      const label = prefix ? `${prefix} (${secSign})` : secSign;
      setSeekToast(`${label} (${formatDuration(nextTime * 1000)})`);

      if (seekToastTimerRef.current !== null) {
        window.clearTimeout(seekToastTimerRef.current);
      }
      seekToastTimerRef.current = window.setTimeout(() => {
        setSeekToast(null);
        seekToastTimerRef.current = null;
      }, 850);
    },
    [duration, inlinePlaying, seekRealtimeStreamTo]
  );

  const selectedIds = useMemo(
    () => selectedVideos.map((v) => v.id),
    [selectedVideos]
  );

  // 単一動画選択時にローカル爆速タグ自動提案を取得（タグ変化時もリアルタイム再計算）
  const singleVideoId = selectedVideos.length === 1 ? selectedVideos[0].id : null;
  const singleVideoTagsKey =
    selectedVideos.length === 1 ? selectedVideos[0].tags.join(",") : "";

  useEffect(() => {
    if (singleVideoId === null) {
      setSuggestions([]);
      return;
    }
    let cancelled = false;
    invoke<TagSuggestion[]>("suggest_tags_for_video", {
      videoId: singleVideoId,
    })
      .then((res) => {
        if (!cancelled) setSuggestions(res);
      })
      .catch(() => {
        if (!cancelled) setSuggestions([]);
      });
    return () => {
      cancelled = true;
    };
  }, [singleVideoId, singleVideoTagsKey, tags.length]);

  const handleAssignSuggested = async (tagId: number) => {
    if (singleVideoId === null || busyTagId !== null) return;
    setBusyTagId(tagId);
    try {
      await invoke("assign_tags", {
        videoIds: [singleVideoId],
        tagIds: [tagId],
      });
      await onChanged();
    } finally {
      setBusyTagId(null);
    }
  };

  // 各タグが選択中動画のうち何件に付いているかを集計
  const tagCountsInSelection = useMemo(() => {
    const map = new Map<number, number>();
    for (const v of selectedVideos) {
      for (const tid of v.tags) {
        map.set(tid, (map.get(tid) ?? 0) + 1);
      }
    }
    return map;
  }, [selectedVideos]);

  const filteredTags = useMemo(() => {
    const q = input.trim().toLowerCase();
    if (!q) return tags;
    return tags.filter((t) => t.name.toLowerCase().includes(q));
  }, [tags, input]);

  const exactExists = useMemo(() => {
    const q = input.trim().toLowerCase();
    if (!q) return true;
    return tags.some((t) => t.name.toLowerCase() === q);
  }, [tags, input]);

  const handleToggleTag = async (tag: TagItem) => {
    if (selectedIds.length === 0 || busyTagId !== null) return;
    setBusyTagId(tag.id);
    try {
      const assignedCount = tagCountsInSelection.get(tag.id) ?? 0;
      const allHave = assignedCount === selectedIds.length;
      if (allHave) {
        await invoke("remove_tags", {
          videoIds: selectedIds,
          tagIds: [tag.id],
        });
      } else {
        await invoke("assign_tags", {
          videoIds: selectedIds,
          tagIds: [tag.id],
        });
      }
      await onChanged();
    } finally {
      setBusyTagId(null);
    }
  };

  const handleQuickCreateAndAssign = async (e: React.FormEvent) => {
    e.preventDefault();
    const name = input.trim();
    if (!name || creating) return;

    // 既に同名タグがある場合はそれを即付与
    const existing = tags.find(
      (t) => t.name.toLowerCase() === name.toLowerCase()
    );
    if (existing) {
      if (selectedIds.length > 0) {
        await handleToggleTag(existing);
      }
      setInput("");
      return;
    }

    setCreating(true);
    try {
      const color = TAG_COLORS[tags.length % TAG_COLORS.length];
      const created = await invoke<TagItem>("create_tag", { name, color });
      if (selectedIds.length > 0) {
        await invoke("assign_tags", {
          videoIds: selectedIds,
          tagIds: [created.id],
        });
      }
      setInput("");
      await onChanged();
    } finally {
      setCreating(false);
    }
  };

  return (
    <aside className="quick-tag-panel" style={{ width }}>
      {/* 最上部: 動画ファイル検索 */}
      <div
        style={{
          padding: "8px 10px",
          borderBottom: "1px solid var(--border)",
          background: "var(--bg-panel)",
        }}
      >
        <div className="search-box" style={{ maxWidth: "none", minWidth: 0 }}>
          <Search size={13} />
          <input
            className="input search-input"
            style={{ paddingRight: search ? 26 : 10, fontSize: 12 }}
            placeholder="ファイル名・パスで検索..."
            value={search}
            onChange={(e) => onSearchChange(e.target.value)}
          />
          {search && (
            <button
              type="button"
              className="btn-icon"
              onClick={() => onSearchChange("")}
              title="検索をクリア"
              style={{
                position: "absolute",
                right: 4,
                top: "50%",
                transform: "translateY(-50%)",
                padding: 2,
              }}
            >
              <X size={12} />
            </button>
          )}
        </div>
      </div>

      <div className="quick-tag-header">
        <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 700 }}>
          <Tag size={14} />
          <span>クイックタグ付与</span>
        </div>
        <button className="btn-icon" onClick={onClose} title="パネルを閉じる">
          <X size={14} />
        </button>
      </div>

      {/* 選択中動画のプレビュー */}
      <div className="quick-tag-target">
        {selectedVideos.length === 0 ? (
          <div className="quick-tag-empty">
            動画をクリックして選択すると、下のタグを 1 クリックで即付与・解除できます。
          </div>
        ) : selectedVideos.length === 1 ? (
          <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
            <img
              src={thumbUrl(
                selectedVideos[0].id,
                thumbVersions[selectedVideos[0].id]
              )}
              alt=""
              className="quick-tag-thumb"
            />
            <div style={{ minWidth: 0, flex: 1 }}>
              <div
                style={{
                  fontSize: 12,
                  fontWeight: 600,
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                }}
                title={selectedVideos[0].filename}
              >
                {selectedVideos[0].filename}
              </div>
              <div style={{ fontSize: 11, color: "var(--text-muted)", marginTop: 2 }}>
                付与済みタグ: {selectedVideos[0].tags.length}個
              </div>
            </div>
          </div>
        ) : (
          <div style={{ fontSize: 12, fontWeight: 600, color: "#93c5fd" }}>
            {selectedVideos.length}件の動画を選択中（一括付与・解除）
          </div>
        )}
      </div>

      {/* 絞り込み＋Enterで即新規作成＆付与 */}
      <form className="quick-tag-form" onSubmit={handleQuickCreateAndAssign}>
        <input
          className="input"
          style={{ flex: 1 }}
          placeholder="タグ検索 / 新規作成 (Enter)..."
          value={input}
          onChange={(e) => setInput(e.target.value)}
          disabled={creating}
        />
        {!exactExists && input.trim() && (
          <button
            type="submit"
            className="btn btn-primary btn-sm"
            disabled={creating}
            title="新規タグを作成して選択動画に付与"
          >
            <Plus size={13} /> 追加
          </button>
        )}
      </form>

      {/* おすすめタグ（ローカル自動提案） */}
      {suggestions.length > 0 && (
        <div className="quick-suggest-box">
          <div className="quick-suggest-title">
            <Sparkles size={12} />
            <span>おすすめタグ（1クリックで付与）</span>
          </div>
          <div className="quick-suggest-list">
            {suggestions.map((s) => (
              <button
                key={s.tagId}
                type="button"
                className="quick-suggest-chip"
                disabled={busyTagId === s.tagId}
                onClick={() => handleAssignSuggested(s.tagId)}
                title={`理由: ${s.reason} (クリックで即付与)`}
              >
                <span
                  className="tag-dot"
                  style={{ background: s.color, width: 7, height: 7 }}
                />
                <span>{s.name}</span>
                <span style={{ fontSize: 9.5, color: "var(--text-muted)" }}>
                  {s.reason}
                </span>
              </button>
            ))}
          </div>
        </div>
      )}

      {/* 1クリックタグボタン一覧 */}
      <div className="quick-tag-list">
        {filteredTags.length === 0 ? (
          <div className="quick-tag-empty">
            {tags.length === 0
              ? "上の入力欄にタグ名を入れて Enter を押すと、タグを作成してそのまま付与できます。"
              : "一致するタグがありません。Enter で新規作成できます。"}
          </div>
        ) : (
          filteredTags.map((tag) => {
            const count = tagCountsInSelection.get(tag.id) ?? 0;
            const allHave = selectedIds.length > 0 && count === selectedIds.length;
            const someHave = selectedIds.length > 1 && count > 0 && count < selectedIds.length;

            return (
              <button
                key={tag.id}
                type="button"
                className={`quick-tag-pill ${
                  allHave ? "assigned" : someHave ? "partial" : ""
                }`}
                style={{
                  borderColor: allHave ? tag.color : undefined,
                  background: allHave ? `${tag.color}2e` : undefined,
                }}
                disabled={selectedIds.length === 0 || busyTagId === tag.id}
                onClick={() => handleToggleTag(tag)}
                title={
                  selectedIds.length === 0
                    ? "先に動画を選択してください"
                    : allHave
                    ? "クリックで解除"
                    : "クリックで即付与"
                }
              >
                <span className="tag-dot" style={{ background: tag.color }} />
                <span className="quick-tag-pill-name">{tag.name}</span>
                {allHave && <Check size={13} style={{ flexShrink: 0 }} />}
                {someHave && (
                  <span style={{ fontSize: 10, opacity: 0.8 }}>
                    {count}/{selectedIds.length}
                  </span>
                )}
              </button>
            );
          })
        )}
      </div>

      {/* 下部: サイドパネル内ミニ再生領域（上下ドラッグで高さ調整可能） */}
      {inlinePlaying && (
        <>
          <div
            className={`panel-resizer-h ${draggingHeight ? "dragging" : ""}`}
            onMouseDown={startResizePlayerHeight}
            onDoubleClick={() => {
              setPlayerHeight(190);
              localStorage.setItem("mv_mini_player_height", "190");
            }}
            title="上下ドラッグでタグ欄と再生画面の高さ比率を調整（ダブルクリックでリセット）"
          />
          <div className="quick-player-box">
            <div className="quick-player-header">
              <span
                style={{
                  flex: 1,
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                  fontWeight: 600,
                }}
                title={inlinePlaying.video.filename}
              >
                {inlinePlaying.video.filename}
              </span>
              <button
                className="btn-icon"
                title="別ウィンドウで開く（現在の再生位置から）"
                onClick={() => {
                  const pos = isRealtimeStreamUrl(effectiveBaseUrlRef.current)
                    ? streamOffsetRef.current + (videoRef.current?.currentTime ?? 0)
                    : videoRef.current?.currentTime;
                  onOpenWindowPlay(inlinePlaying.video, pos);
                }}
              >
                <ExternalLink size={12} />
              </button>
              <button
                className="btn-icon"
                title="再生を閉じる"
                onClick={onStopInlinePlay}
              >
                <X size={13} />
              </button>
            </div>
            <div
              className="quick-player-stage"
              style={{ height: `${playerHeight}px` }}
              onWheel={handleMiniWheel}
              onMouseMove={handleMiniStageMouseMove}
              onMouseLeave={() => setHoverSeekHint(null)}
            >
            <video
              key={effectiveSrc}
              ref={videoRef}
              src={effectiveSrc}
              className="quick-player-video"
              autoPlay
              playsInline
              onClick={toggleMiniPlayPause}
              onError={() => {
                // 直接再生 (/video/<id>) が失敗した場合（HEVC 等）はリアルタイム WebM ストリームへ自動切替
                if (effectiveBaseUrlRef.current.includes("/video/")) {
                  const fallbackBase = effectiveBaseUrlRef.current.replace("/video/", "/stream/");
                  effectiveBaseUrlRef.current = fallbackBase;
                  const totalDur =
                    inlinePlaying.video.durationMs > 0
                      ? inlinePlaying.video.durationMs / 1000
                      : 0;
                  setDuration(totalDur);
                  seekRealtimeStreamTo(fallbackBase, inlinePlaying.startSeconds ?? 0);
                }
              }}
              onLoadedMetadata={() => {
                if (videoRef.current) {
                  videoRef.current.volume = volume;
                  videoRef.current.muted = muted;
                  if (isRealtimeStreamUrl(effectiveBaseUrlRef.current)) {
                    const totalDur =
                      inlinePlaying.video.durationMs > 0
                        ? inlinePlaying.video.durationMs / 1000
                        : 0;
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
                  !isRealtimeStreamUrl(effectiveBaseUrlRef.current) &&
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
                if (videoRef.current && !draggingSeekRef.current && wheelTargetSecRef.current === null) {
                  const t = videoRef.current.currentTime || 0;
                  setCurrentTime(
                    isRealtimeStreamUrl(effectiveBaseUrlRef.current)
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
            />
            {seekToast ? (
              <div
                className="player-seek-toast"
                style={{ top: 8, padding: "3px 10px", fontSize: 11 }}
              >
                {seekToast}
              </div>
            ) : hoverSeekHint ? (
              <div
                className="player-seek-toast"
                style={{ top: 8, padding: "2px 9px", fontSize: 10.5, opacity: 0.82 }}
              >
                ホイール: {hoverSeekHint}
              </div>
            ) : null}
          </div>
          <div className="player-controls" style={{ padding: "4px 10px 8px", gap: 4 }}>
            <div
              ref={seekBarRef}
              className="player-seek-hitarea"
              onMouseDown={handleMiniSeekMouseDown}
              title="クリックまたはドラッグで再生位置を移動"
            >
              <div className="player-seek-track">
                <div
                  className="player-seek-fill"
                  style={{ width: `${miniProgressPercent}%` }}
                />
              </div>
              <div
                className="player-seek-thumb"
                style={{ left: `${miniProgressPercent}%` }}
              />
            </div>
            <div className="player-controls-row" style={{ gap: 6, fontSize: 11 }}>
              <button
                className="btn-icon"
                onClick={toggleMiniPlayPause}
                title="再生 / 一時停止"
              >
                {isPlaying ? <Pause size={13} /> : <Play size={13} fill="currentColor" />}
              </button>
              <span>
                {formatDuration(currentTime * 1000)} / {formatDuration(duration * 1000)}
              </span>
              <div
                style={{
                  marginLeft: "auto",
                  display: "flex",
                  alignItems: "center",
                  gap: 4,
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
                  {muted || volume === 0 ? <VolumeX size={13} /> : <Volume2 size={13} />}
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
                  style={{ width: 60 }}
                  title="音量"
                />
              </div>
            </div>
          </div>
          </div>
        </>
      )}
    </aside>
  );
};
