import React, { useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, ExternalLink, Plus, Tag, X } from "lucide-react";
import { TAG_COLORS, TagItem, VideoItem, thumbUrl } from "../types";

interface Props {
  tags: TagItem[];
  selectedVideos: VideoItem[];
  thumbVersions: Record<number, number>;
  width: number;
  inlinePlaying: { video: VideoItem; url: string } | null;
  onStopInlinePlay: () => void;
  onOpenWindowPlay: (video: VideoItem) => void;
  onClose: () => void;
  onChanged: () => Promise<void>;
}

export const QuickTagPanel: React.FC<Props> = ({
  tags,
  selectedVideos,
  thumbVersions,
  width,
  inlinePlaying,
  onStopInlinePlay,
  onOpenWindowPlay,
  onClose,
  onChanged,
}) => {
  const [input, setInput] = useState("");
  const [busyTagId, setBusyTagId] = useState<number | null>(null);
  const [creating, setCreating] = useState(false);

  const selectedIds = useMemo(
    () => selectedVideos.map((v) => v.id),
    [selectedVideos]
  );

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

      {/* 下部: サイドパネル内ミニ再生領域 */}
      {inlinePlaying && (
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
              title="別ウィンドウで開く"
              onClick={() => onOpenWindowPlay(inlinePlaying.video)}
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
          <div className="quick-player-stage">
            <video
              key={inlinePlaying.url}
              src={inlinePlaying.url}
              className="quick-player-video"
              controls
              autoPlay
              loop
              playsInline
            />
          </div>
        </div>
      )}
    </aside>
  );
};
