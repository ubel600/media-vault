import React, { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Plus, Tag, Trash2, X } from "lucide-react";
import { TAG_COLORS, TagItem } from "../types";

interface Props {
  tags: TagItem[];
  targetVideoIds: number[];
  onClose: () => void;
  onChanged: () => Promise<void>;
}

export const TagManagerModal: React.FC<Props> = ({
  tags,
  targetVideoIds,
  onClose,
  onChanged,
}) => {
  const [newName, setNewName] = useState("");
  const [newColor, setNewColor] = useState(TAG_COLORS[0]);
  const [checkedTagIds, setCheckedTagIds] = useState<Set<number>>(new Set());
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const toggleCheck = (id: number) => {
    setCheckedTagIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleCreateTag = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newName.trim()) return;
    setError(null);
    setBusy(true);
    try {
      const created = await invoke<TagItem>("create_tag", {
        name: newName.trim(),
        color: newColor,
      });
      setNewName("");
      setCheckedTagIds((prev) => new Set(prev).add(created.id));
      await onChanged();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleAssign = async () => {
    if (targetVideoIds.length === 0 || checkedTagIds.size === 0) return;
    setBusy(true);
    try {
      await invoke("assign_tags", {
        videoIds: targetVideoIds,
        tagIds: Array.from(checkedTagIds),
      });
      await onChanged();
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRemoveFromVideos = async () => {
    if (targetVideoIds.length === 0 || checkedTagIds.size === 0) return;
    setBusy(true);
    try {
      await invoke("remove_tags", {
        videoIds: targetVideoIds,
        tagIds: Array.from(checkedTagIds),
      });
      await onChanged();
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteTag = async (id: number) => {
    setBusy(true);
    try {
      await invoke("delete_tag", { id });
      setCheckedTagIds((prev) => {
        const next = new Set(prev);
        next.delete(id);
        return next;
      });
      await onChanged();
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
            <Tag size={16} />
            {targetVideoIds.length > 0
              ? `タグを編集（選択中: ${targetVideoIds.length}件）`
              : "タグ管理"}
          </div>
          <button className="btn-icon" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        <div className="modal-body">
          <form
            onSubmit={handleCreateTag}
            style={{ display: "flex", flexDirection: "column", gap: 8 }}
          >
            <div style={{ display: "flex", gap: 8 }}>
              <input
                className="input"
                style={{ flex: 1 }}
                placeholder="新しいタグ名を入力..."
                value={newName}
                onChange={(e) => setNewName(e.target.value)}
                disabled={busy}
              />
              <button
                type="submit"
                className="btn btn-primary"
                disabled={busy || !newName.trim()}
              >
                <Plus size={14} /> 作成
              </button>
            </div>
            <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
              <span style={{ fontSize: 11, color: "var(--text-muted)" }}>色:</span>
              {TAG_COLORS.map((c) => (
                <button
                  key={c}
                  type="button"
                  onClick={() => setNewColor(c)}
                  style={{
                    width: 18,
                    height: 18,
                    borderRadius: "50%",
                    background: c,
                    border:
                      newColor === c
                        ? "2px solid #fff"
                        : "2px solid transparent",
                    cursor: "pointer",
                  }}
                />
              ))}
            </div>
          </form>

          {error && (
            <div style={{ color: "#fca5a5", fontSize: 12 }}>{error}</div>
          )}

          <div
            style={{
              display: "flex",
              flexDirection: "column",
              gap: 4,
              maxHeight: 320,
              overflowY: "auto",
            }}
          >
            {tags.length === 0 ? (
              <div style={{ color: "var(--text-muted)", padding: 16, textAlign: "center" }}>
                まだタグがありません。上の入力欄から作成できます。
              </div>
            ) : (
              tags.map((tag) => {
                const checked = checkedTagIds.has(tag.id);
                return (
                  <div
                    key={tag.id}
                    className={`nav-item ${checked ? "active" : ""}`}
                    onClick={() => toggleCheck(tag.id)}
                  >
                    <span
                      className="tag-dot"
                      style={{ background: tag.color }}
                    />
                    <span className="nav-item-label">{tag.name}</span>
                    <span className="nav-count">{tag.count}</span>
                    {checked && <Check size={14} />}
                    <button
                      className="btn-icon"
                      title="タグ自体を削除"
                      onClick={(e) => {
                        e.stopPropagation();
                        handleDeleteTag(tag.id);
                      }}
                    >
                      <Trash2 size={13} />
                    </button>
                  </div>
                );
              })
            )}
          </div>
        </div>

        <div className="modal-footer">
          <button className="btn" onClick={onClose}>
            閉じる
          </button>
          {targetVideoIds.length > 0 && (
            <div style={{ display: "flex", gap: 8 }}>
              <button
                className="btn btn-danger"
                disabled={busy || checkedTagIds.size === 0}
                onClick={handleRemoveFromVideos}
              >
                選択動画から解除
              </button>
              <button
                className="btn btn-primary"
                disabled={busy || checkedTagIds.size === 0}
                onClick={handleAssign}
              >
                選択動画に付与 ({checkedTagIds.size})
              </button>
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
