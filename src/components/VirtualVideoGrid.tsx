import React, { useEffect, useMemo, useRef, useState } from "react";
import { ExternalLink, Film, Play, Square } from "lucide-react";
import {
  CardDisplayOptions,
  TagItem,
  VideoItem,
  formatBytes,
  formatDuration,
  resolutionBadge,
  thumbUrl,
} from "../types";

interface Props {
  videos: VideoItem[];
  tagsMap: Map<number, TagItem>;
  thumbVersions: Record<number, number>;
  cardWidth: number;
  displayOptions: CardDisplayOptions;
  selectedIds: Set<number>;
  inlinePlaying: { videoId: number; url: string } | null;
  onSelect: (video: VideoItem, event: React.MouseEvent) => void;
  onInlinePlay: (video: VideoItem) => void;
  onStopInlinePlay: () => void;
  onPlay: (video: VideoItem) => void;
  onContextMenu: (video: VideoItem, event: React.MouseEvent) => void;
}

const GAP = 12;
const OVERSCAN_ROWS = 2;

export const VirtualVideoGrid: React.FC<Props> = ({
  videos,
  tagsMap,
  thumbVersions,
  cardWidth,
  displayOptions,
  selectedIds,
  inlinePlaying,
  onSelect,
  onInlinePlay,
  onStopInlinePlay,
  onPlay,
  onContextMenu,
}) => {
  const viewportRef = useRef<HTMLDivElement | null>(null);
  const [viewportWidth, setViewportWidth] = useState(900);
  const [viewportHeight, setViewportHeight] = useState(640);
  const [scrollTop, setScrollTop] = useState(0);
  const rafRef = useRef<number | null>(null);

  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;

    const updateSize = () => {
      // パディング 16px * 2 を差し引いた内側幅
      setViewportWidth(Math.max(240, el.clientWidth - 32));
      setViewportHeight(el.clientHeight);
    };
    updateSize();

    const observer = new ResizeObserver(updateSize);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const handleScroll = () => {
    if (rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      if (viewportRef.current) {
        setScrollTop(viewportRef.current.scrollTop);
      }
    });
  };

  const showAnyBody =
    displayOptions.showFilename ||
    displayOptions.showMeta ||
    displayOptions.showTags;

  const isCompact = cardWidth <= 130;

  const layout = useMemo(() => {
    const gap = isCompact ? 8 : GAP;
    const cols = Math.max(1, Math.floor((viewportWidth + gap) / (cardWidth + gap)));
    // 余白を埋めるためにカードが過剰に引き伸ばされないよう上限を設ける
    const filledWidth = (viewportWidth - gap * (cols - 1)) / cols;
    const actualCardWidth = Math.min(cardWidth * 1.25, filledWidth);
    const thumbHeight = Math.round((actualCardWidth * 9) / 16);
    const metaHeight = showAnyBody
      ? (isCompact ? 10 : 14) +
        (displayOptions.showFilename ? (isCompact ? 17 : 20) : 0) +
        (displayOptions.showMeta ? (isCompact ? 15 : 18) : 0) +
        (displayOptions.showTags ? (isCompact ? 19 : 22) : 0)
      : 0;
    const cardHeight = thumbHeight + metaHeight;
    const rowHeight = cardHeight + gap;
    const totalRows = Math.ceil(videos.length / cols);
    const totalHeight = Math.max(0, totalRows * rowHeight - gap);

    const startRow = Math.max(0, Math.floor(scrollTop / rowHeight) - OVERSCAN_ROWS);
    const endRow = Math.min(
      totalRows - 1,
      Math.ceil((scrollTop + viewportHeight) / rowHeight) + OVERSCAN_ROWS
    );

    return {
      gap,
      cols,
      actualCardWidth,
      cardHeight,
      rowHeight,
      totalHeight,
      startRow,
      endRow,
    };
  }, [
    viewportWidth,
    viewportHeight,
    scrollTop,
    cardWidth,
    isCompact,
    videos.length,
    showAnyBody,
    displayOptions.showFilename,
    displayOptions.showMeta,
    displayOptions.showTags,
  ]);

  const visibleItems = useMemo(() => {
    const items: Array<{ video: VideoItem; top: number; left: number }> = [];
    if (videos.length === 0 || layout.endRow < layout.startRow) return items;

    for (let row = layout.startRow; row <= layout.endRow; row++) {
      for (let col = 0; col < layout.cols; col++) {
        const index = row * layout.cols + col;
        if (index >= videos.length) break;
        items.push({
          video: videos[index],
          top: row * layout.rowHeight,
          left: col * (layout.actualCardWidth + layout.gap),
        });
      }
    }
    return items;
  }, [videos, layout]);

  return (
    <div ref={viewportRef} className="grid-viewport" onScroll={handleScroll}>
      <div className="grid-spacer" style={{ height: `${layout.totalHeight}px` }}>
        {visibleItems.map(({ video, top, left }) => {
          const isSelected = selectedIds.has(video.id);
          const resLabel = resolutionBadge(video.width, video.height);
          return (
            <div
              key={video.id}
              className={`video-card ${isSelected ? "selected" : ""}`}
              style={{
                top: `${top}px`,
                left: `${left}px`,
                width: `${layout.actualCardWidth}px`,
                height: `${layout.cardHeight}px`,
              }}
              onClick={(e) => onSelect(video, e)}
              onDoubleClick={() => onPlay(video)}
              onContextMenu={(e) => {
                e.preventDefault();
                onContextMenu(video, e);
              }}
            >
              <div className="thumb-box">
                {inlinePlaying && inlinePlaying.videoId === video.id ? (
                  <>
                    <video
                      key={inlinePlaying.url}
                      src={inlinePlaying.url}
                      className="thumb-inline-video"
                      controls
                      autoPlay
                      loop
                      playsInline
                      onClick={(e) => e.stopPropagation()}
                      onDoubleClick={(e) => e.stopPropagation()}
                    />
                    <button
                      type="button"
                      className="thumb-corner-btn thumb-btn-top-right always-visible"
                      onClick={(e) => {
                        e.stopPropagation();
                        onStopInlinePlay();
                      }}
                      title="サムネイル再生を停止"
                    >
                      <Square size={12} fill="currentColor" />
                    </button>
                  </>
                ) : (
                  <>
                    {video.thumbReady ? (
                      <img
                        src={thumbUrl(video.id, thumbVersions[video.id])}
                        alt={video.filename}
                        loading="lazy"
                        decoding="async"
                      />
                    ) : (
                      <div className="thumb-placeholder">
                        <Film size={24} />
                        <span>
                          {video.thumbFailed ? "サムネ取得不可" : "サムネ生成中"}
                        </span>
                      </div>
                    )}

                    {resLabel && <span className="thumb-badge-res">{resLabel}</span>}
                    <span className="thumb-badge-duration">
                      {formatDuration(video.durationMs)}
                    </span>

                    {/* 右上: サムネイル上でインライン再生（そのままタグ付与可能） */}
                    <button
                      type="button"
                      className="thumb-corner-btn thumb-btn-top-right"
                      onClick={(e) => {
                        e.stopPropagation();
                        onInlinePlay(video);
                      }}
                      title="サムネイル上で再生（選択状態のままタグ付与可能）"
                    >
                      <Play size={13} fill="currentColor" style={{ marginLeft: 1 }} />
                    </button>

                    {/* 右下: 固定サイズ別ウィンドウで再生 */}
                    <button
                      type="button"
                      className="thumb-corner-btn thumb-btn-bottom-right"
                      onClick={(e) => {
                        e.stopPropagation();
                        onPlay(video);
                      }}
                      title="固定サイズ別ウィンドウで再生"
                    >
                      <ExternalLink size={13} />
                    </button>
                  </>
                )}
              </div>

              {showAnyBody && (
                <div
                  className="card-body"
                  style={isCompact ? { padding: "4px 6px", gap: 3 } : undefined}
                >
                  {displayOptions.showFilename && (
                    <div
                      className="card-title"
                      style={isCompact ? { fontSize: 11 } : undefined}
                      title={video.path}
                    >
                      {video.filename}
                    </div>
                  )}
                  {displayOptions.showMeta && (
                    <div
                      className="card-meta"
                      style={isCompact ? { fontSize: 10 } : undefined}
                    >
                      <span>
                        {isCompact
                          ? `▶ ${video.playCount}`
                          : video.width > 0
                          ? `${video.width}×${video.height}`
                          : "解析待ち"}
                      </span>
                      <span
                        style={{
                          display: "inline-flex",
                          gap: 8,
                          alignItems: "center",
                        }}
                      >
                        {!isCompact && (
                          <span
                            title="再生回数"
                            style={{
                              color: video.playCount > 0 ? "#93c5fd" : undefined,
                              fontWeight: video.playCount > 0 ? 600 : 400,
                            }}
                          >
                            ▶ {video.playCount}回
                          </span>
                        )}
                        <span>{formatBytes(video.size)}</span>
                      </span>
                    </div>
                  )}
                  {displayOptions.showTags && (
                    <div className="card-tags">
                      {video.tags.slice(0, 4).map((tid) => {
                        const tag = tagsMap.get(tid);
                        if (!tag) return null;
                        return (
                          <span
                            key={tid}
                            className="tag-chip"
                            style={{ borderLeft: `3px solid ${tag.color}` }}
                          >
                            {tag.name}
                          </span>
                        );
                      })}
                      {video.tags.length > 4 && (
                        <span className="tag-chip">+{video.tags.length - 4}</span>
                      )}
                    </div>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
};
