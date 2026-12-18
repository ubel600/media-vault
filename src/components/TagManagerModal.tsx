import React, { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Pencil, Plus, Tag, Trash2, X } from "lucide-react";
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

  // インライン編集状態
  const [editingId, setEditingId] = useState<number | null>(null);
  const [editName, setEditName] = useState("");
  const [editColor, setEditColor] = useState(TAG_COLORS[0]);
  const [confirmDeleteTag, setConfirmDeleteTag] = useState<TagItem | null>(null);

  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const toggleCheck = (id: number) => {
    if (editingId === id) return;
    setCheckedTagIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const startEdit = (tag: TagItem) => {
    setError(null);
    setEditingId(tag.id);
    setEditName(tag.name);
    setEditColor(tag.color);
  };

  const cancelEdit = () => {
    setEditingId(null);
    setEditName("");
  };

  const handleSaveEdit = async (id: number) => {
    if (!editName.trim()) return;
    setError(null);
    setBusy(true);
    try {
      await invoke("update_tag", {
        id,
        name: editName.trim(),
        color: editColor,
      });
      setEditingId(null);
      await onChanged();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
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
      if (editingId === id) setEditingId(null);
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
    <div className="modal-backdrop">
      <div
        className="modal-panel modal-panel-sm"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-header">
          <div className="modal-title">
            <Tag size={16} />
            {targetVideoIds.length > 0
              ? `タグを編集（選択中: ${targetVideoIds.length}件）`
              : "タグ管理（作成・編集・削除）"}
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
              maxHeight: 340,
              overflowY: "auto",
            }}
          >
            {tags.length === 0 ? (
              <div
                style={{
                  color: "var(--text-muted)",
                  padding: 16,
                  textAlign: "center",
                }}
              >
                まだタグがありません。上の入力欄から作成できます。
              </div>
            ) : (
              tags.map((tag) => {
                const checked = checkedTagIds.has(tag.id);
                const isEditing = editingId === tag.id;

                if (isEditing) {
                  return (
                    <div
                      key={tag.id}
                      style={{
                        padding: 10,
                        borderRadius: 8,
                        background: "var(--bg-panel)",
                        border: "1px solid var(--accent)",
                        display: "flex",
                        flexDirection: "column",
                        gap: 8,
                      }}
                    >
                      <div style={{ display: "flex", gap: 6 }}>
                        <input
                          className="input"
                          style={{ flex: 1 }}
                          value={editName}
                          autoFocus
                          onChange={(e) => setEditName(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") handleSaveEdit(tag.id);
                            if (e.key === "Escape") cancelEdit();
                          }}
                          disabled={busy}
                        />
                        <button
                          className="btn btn-sm btn-primary"
                          disabled={busy || !editName.trim()}
                          onClick={() => handleSaveEdit(tag.id)}
                        >
                          <Check size={13} /> 保存
                        </button>
                        <button
                          className="btn btn-sm"
                          disabled={busy}
                          onClick={cancelEdit}
                        >
                          取消
                        </button>
                      </div>
                      <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                        <span style={{ fontSize: 11, color: "var(--text-muted)" }}>
                          色:
                        </span>
                        {TAG_COLORS.map((c) => (
                          <button
                            key={c}
                            type="button"
                            onClick={() => setEditColor(c)}
                            style={{
                              width: 17,
                              height: 17,
                              borderRadius: "50%",
                              background: c,
                              border:
                                editColor === c
                                  ? "2px solid #fff"
                                  : "2px solid transparent",
                              cursor: "pointer",
                            }}
                          />
                        ))}
                      </div>
                    </div>
                  );
                }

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
                      title="タグ名・色を編集"
                      onClick={(e) => {
                        e.stopPropagation();
                        startEdit(tag);
                      }}
                    >
                      <Pencil size={13} />
                    </button>
                    <button
                      className="btn-icon"
                      title="タグ自体を削除"
                      onClick={(e) => {
                        e.stopPropagation();
                        setConfirmDeleteTag(tag);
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

      {/* タグ削除の確認ダイアログ */}
      {confirmDeleteTag && (
        <div className="modal-backdrop" style={{ zIndex: 1100 }}>
          <div
            className="modal-panel modal-panel-sm"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="modal-header">
              <div className="modal-title">
                <Trash2 size={16} />
                タグの削除確認
              </div>
              <button
                className="btn-icon"
                disabled={busy}
                onClick={() => setConfirmDeleteTag(null)}
              >
                <X size={16} />
              </button>
            </div>
            <div className="modal-body">
              <div style={{ lineHeight: 1.6 }}>
                以下のタグを削除してもよろしいですか？
              </div>
              <div
                style={{
                  padding: "8px 10px",
                  background: "var(--bg-panel)",
                  border: "1px solid var(--border)",
                  borderRadius: 6,
                  display: "flex",
                  alignItems: "center",
                  gap: 8,
                  fontSize: 13,
                }}
              >
                <span
                  className="tag-dot"
                  style={{ background: confirmDeleteTag.color }}
                />
                <strong>{confirmDeleteTag.name}</strong>
                <span style={{ fontSize: 11, color: "var(--text-muted)", marginLeft: "auto" }}>
                  付与中の動画: {confirmDeleteTag.count}件
                </span>
              </div>
              <div style={{ fontSize: 11, color: "var(--text-secondary)" }}>
                ※このタグと動画の紐付けはすべて解除されます（動画ファイル本体は削除されません）。
              </div>
            </div>
            <div className="modal-footer">
              <button
                className="btn"
                disabled={busy}
                onClick={() => setConfirmDeleteTag(null)}
              >
                キャンセル
              </button>
              <button
                className="btn btn-danger"
                disabled={busy}
                onClick={async () => {
                  const target = confirmDeleteTag;
                  setConfirmDeleteTag(null);
                  await handleDeleteTag(target.id);
                }}
              >
                <Trash2 size={14} /> タグを削除する
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
