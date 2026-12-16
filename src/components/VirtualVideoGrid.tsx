import React, { useEffect, useMemo, useRef, useState } from "react";
import { Film, Folder } from "lucide-react";
import {
  CardDisplayOptions,
  TagItem,
  VideoItem,
  formatBytes,
  formatDuration,
  multiThumbUrl,
  thumbUrl,
} from "../types";

interface Props {
  videos: VideoItem[];
  tagsMap: Map<number, TagItem>;
  thumbVersions: Record<number, number>;
  cardWidth: number;
  thumbMode: "single" | "multi5";
  displayOptions: CardDisplayOptions;
  selectedIds: Set<number>;
  onSelect: (video: VideoItem, event: React.MouseEvent) => void;
  onInlinePlay: (video: VideoItem, startSeconds?: number) => void;
  onPlay: (video: VideoItem, startSeconds?: number) => void;
  onContextMenu: (video: VideoItem, event: React.MouseEvent) => void;
}

const GAP = 12;
const OVERSCAN_ROWS = 2;
const SCENE_SLOTS = [0, 1, 2, 3, 4] as const;
// 1枚目クリック時は0秒（先頭）から開始、2〜5枚目はそれぞれのシーン位置から開始
const SCENE_CLICK_RATIOS = [0, 0.3, 0.5, 0.7, 0.9] as const;

function calcClickedStartSeconds(
  isMulti5: boolean,
  video: VideoItem,
  event: React.MouseEvent<HTMLDivElement>
): number | undefined {
  if (!isMulti5 || video.durationMs <= 0) return undefined;
  const rect = event.currentTarget.getBoundingClientRect();
  if (rect.width <= 0) return undefined;
  const relX = Math.max(0, Math.min(0.9999, (event.clientX - rect.left) / rect.width));
  const slot = Math.min(4, Math.max(0, Math.floor(relX * 5)));
  return (video.durationMs / 1000) * SCENE_CLICK_RATIOS[slot];
}

function getParentFolderName(videoPath: string, fallbackFolderPath: string): string {
  const parts = videoPath.split(/[\\/]/).filter(Boolean);
  if (parts.length >= 2) {
    return parts[parts.length - 2];
  }
  return fallbackFolderPath.split(/[\\/]/).filter(Boolean).pop() || fallbackFolderPath;
}

export const VirtualVideoGrid: React.FC<Props> = ({
  videos,
  tagsMap,
  thumbVersions,
  cardWidth,
  thumbMode,
  displayOptions,
  selectedIds,
  onSelect,
  onInlinePlay,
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

  const isMulti5 = thumbMode === "multi5";
  const isCompact = !isMulti5 && cardWidth <= 130;
  const showAnyBody = !isMulti5 && (displayOptions.showMeta || displayOptions.showTags);

  const layout = useMemo(() => {
    const gap = isMulti5 ? 4 : isCompact ? 8 : GAP;
    const cols = isMulti5
      ? 1
      : Math.max(1, Math.floor((viewportWidth + gap) / (cardWidth + gap)));
    // 余白を埋めるためにカードが過剰に引き伸ばされないよう上限を設ける
    const filledWidth = (viewportWidth - gap * (cols - 1)) / cols;
    const actualCardWidth = isMulti5
      ? viewportWidth
      : Math.min(cardWidth * 1.25, filledWidth);
    const thumbHeight = isMulti5
      ? Math.min(
          Math.round(((viewportWidth - 8) / 5) * (9 / 16)),
          cardWidth <= 120 ? 78 : cardWidth <= 160 ? 108 : 142
        )
      : Math.round((actualCardWidth * 9) / 16);
    const metaHeight =
      !isMulti5 && showAnyBody
        ? (isCompact ? 10 : 14) +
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
      thumbHeight,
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
    isMulti5,
    isCompact,
    videos.length,
    showAnyBody,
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
              onClick={(e) => {
                onSelect(video, e);
                if (!e.ctrlKey && !e.metaKey && !e.shiftKey) {
                  onInlinePlay(video, calcClickedStartSeconds(isMulti5, video, e));
                }
              }}
              onDoubleClick={(e) => {
                onPlay(video, calcClickedStartSeconds(isMulti5, video, e));
              }}
              onContextMenu={(e) => {
                e.preventDefault();
                onContextMenu(video, e);
              }}
            >
              <div
                className="thumb-box"
                style={{
                  aspectRatio: "auto",
                  height: `${layout.thumbHeight}px`,
                }}
              >
                {isMulti5 ? (
                  <div className="thumb-strip-5">
                    {SCENE_SLOTS.map((slot) => (
                      <img
                        key={slot}
                        src={multiThumbUrl(video.id, slot, thumbVersions[video.id])}
                        alt={`${video.filename} #${slot + 1}`}
                        loading="lazy"
                        decoding="async"
                      />
                    ))}
                  </div>
                ) : video.thumbReady ? (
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

                {isMulti5 ? (
                  <>
                    {displayOptions.showFilename || displayOptions.showMeta ? (
                      <div className="thumb-overlay-top">
                        {displayOptions.showFilename && (
                          <span
                            className="thumb-overlay-badge thumb-overlay-title"
                            title={video.path}
                          >
                            {video.filename}
                          </span>
                        )}
                        {displayOptions.showMeta && (
                          <span className="thumb-overlay-badge thumb-overlay-top-right">
                            <span
                              style={{
                                color: video.playCount > 0 ? "#93c5fd" : undefined,
                                fontWeight: video.playCount > 0 ? 600 : 400,
                              }}
                            >
                              ▶ {video.playCount}回
                            </span>
                            <span style={{ opacity: 0.55 }}> / </span>
                            <span className="thumb-overlay-duration-text">
                              {formatDuration(video.durationMs)}
                            </span>
                          </span>
                        )}
                      </div>
                    ) : null}

                    {displayOptions.showTags || displayOptions.showMeta ? (
                      <div className="thumb-overlay-bottom">
                        {displayOptions.showTags && (
                          <div className="thumb-overlay-tags-group">
                            <span
                              className="thumb-overlay-tag thumb-overlay-folder"
                              title={`フォルダ: ${video.path}`}
                            >
                              <Folder size={10} />
                              {getParentFolderName(video.path, video.folderPath)}
                            </span>
                            {video.tags.slice(0, 8).map((tid) => {
                              const tag = tagsMap.get(tid);
                              if (!tag) return null;
                              return (
                                <span
                                  key={tid}
                                  className="thumb-overlay-tag"
                                  style={{ borderLeft: `3px solid ${tag.color}` }}
                                >
                                  {tag.name}
                                </span>
                              );
                            })}
                            {video.tags.length > 8 && (
                              <span className="thumb-overlay-tag">
                                +{video.tags.length - 8}
                              </span>
                            )}
                          </div>
                        )}
                        {displayOptions.showMeta && (
                          <span className="thumb-overlay-badge thumb-overlay-bottom-right">
                            {video.width > 0
                              ? `${video.width}×${video.height}`
                              : "解析待ち"}
                            {" / "}
                            {formatBytes(video.size)}
                          </span>
                        )}
                      </div>
                    ) : null}
                  </>
                ) : (
                  displayOptions.showMeta && (
                    <span className="thumb-badge-duration">
                      {formatDuration(video.durationMs)}
                    </span>
                  )
                )}
              </div>

              {!isMulti5 && showAnyBody && (
                <div
                  className="card-body"
                  style={isCompact ? { padding: "4px 6px", gap: 3 } : undefined}
                >
                  {displayOptions.showMeta && (
                    <div
                      className="card-meta"
                      style={isCompact ? { fontSize: 10 } : undefined}
                    >
                      <span
                        title="再生回数"
                        style={{
                          color: video.playCount > 0 ? "#93c5fd" : undefined,
                          fontWeight: video.playCount > 0 ? 600 : 400,
                        }}
                      >
                        {isCompact ? `▶ ${video.playCount}` : `▶ ${video.playCount}回`}
                      </span>
                      <span
                        style={{
                          display: "inline-flex",
                          gap: 8,
                          alignItems: "center",
                        }}
                      >
                        {!isCompact && (
                          <span>
                            {video.width > 0
                              ? `${video.width}×${video.height}`
                              : "解析待ち"}
                          </span>
                        )}
                        <span>{formatBytes(video.size)}</span>
                      </span>
                    </div>
                  )}
                  {displayOptions.showTags && (
                    <div className="card-tags">
                      <span
                        className="tag-chip"
                        style={{
                          background: "rgba(148, 163, 184, 0.14)",
                          color: "#cbd5e1",
                          border: "1px solid rgba(148, 163, 184, 0.25)",
                        }}
                        title={`フォルダ: ${video.path}`}
                      >
                        <Folder size={10} />
                        {getParentFolderName(video.path, video.folderPath)}
                      </span>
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
