import React, { useEffect, useMemo, useRef, useState } from "react";
import { Film, Play } from "lucide-react";
import {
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
  selectedIds: Set<number>;
  onSelect: (video: VideoItem, event: React.MouseEvent) => void;
  onPlay: (video: VideoItem) => void;
  onContextMenu: (video: VideoItem, event: React.MouseEvent) => void;
}

const GAP = 12;
const META_HEIGHT = 74;
const OVERSCAN_ROWS = 2;

export const VirtualVideoGrid: React.FC<Props> = ({
  videos,
  tagsMap,
  thumbVersions,
  cardWidth,
  selectedIds,
  onSelect,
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

  const layout = useMemo(() => {
    const cols = Math.max(1, Math.floor((viewportWidth + GAP) / (cardWidth + GAP)));
    const actualCardWidth = (viewportWidth - GAP * (cols - 1)) / cols;
    const thumbHeight = Math.round((actualCardWidth * 9) / 16);
    const cardHeight = thumbHeight + META_HEIGHT;
    const rowHeight = cardHeight + GAP;
    const totalRows = Math.ceil(videos.length / cols);
    const totalHeight = Math.max(0, totalRows * rowHeight - GAP);

    const startRow = Math.max(0, Math.floor(scrollTop / rowHeight) - OVERSCAN_ROWS);
    const endRow = Math.min(
      totalRows - 1,
      Math.ceil((scrollTop + viewportHeight) / rowHeight) + OVERSCAN_ROWS
    );

    return {
      cols,
      actualCardWidth,
      cardHeight,
      rowHeight,
      totalHeight,
      startRow,
      endRow,
    };
  }, [viewportWidth, viewportHeight, scrollTop, cardWidth, videos.length]);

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
          left: col * (layout.actualCardWidth + GAP),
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
                    <span>サムネ生成中</span>
                  </div>
                )}

                {resLabel && <span className="thumb-badge-res">{resLabel}</span>}
                <span className="thumb-badge-duration">
                  {formatDuration(video.durationMs)}
                </span>

                <div
                  className="thumb-play-overlay"
                  onClick={(e) => {
                    e.stopPropagation();
                    onPlay(video);
                  }}
                  title="固定サイズ別ウィンドウで再生"
                >
                  <div className="play-circle">
                    <Play size={18} fill="currentColor" style={{ marginLeft: 2 }} />
                  </div>
                </div>
              </div>

              <div className="card-body">
                <div className="card-title" title={video.path}>
                  {video.filename}
                </div>
                <div className="card-meta">
                  <span>
                    {video.width > 0 ? `${video.width}×${video.height}` : "解析待ち"}
                  </span>
                  <span style={{ display: "inline-flex", gap: 8, alignItems: "center" }}>
                    <span
                      title="再生回数"
                      style={{
                        color: video.playCount > 0 ? "#93c5fd" : undefined,
                        fontWeight: video.playCount > 0 ? 600 : 400,
                      }}
                    >
                      ▶ {video.playCount}回
                    </span>
                    <span>{formatBytes(video.size)}</span>
                  </span>
                </div>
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
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
};
