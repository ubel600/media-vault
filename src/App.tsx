import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  ArrowDownAZ,
  ArrowUpAZ,
  Copy,
  Download,
  ExternalLink,
  Film,
  FolderOpen,
  FolderPlus,
  Image as ImageIcon,
  Layers,
  Play,
  RefreshCw,
  Settings,
  SlidersHorizontal,
  Tag,
  Trash2,
  X,
} from "lucide-react";
import {
  AppStats,
  CardDisplayOptions,
  FolderItem,
  ScanProgress,
  TagItem,
  UpdateCheckResult,
  UpdateConfig,
  VideoItem,
  formatBytes,
} from "./types";
import { VirtualVideoGrid } from "./components/VirtualVideoGrid";
import { TagManagerModal } from "./components/TagManagerModal";
import { DuplicateModal } from "./components/DuplicateModal";
import { ThumbnailModal } from "./components/ThumbnailModal";
import { QuickTagPanel } from "./components/QuickTagPanel";
import { UpdateModal } from "./components/UpdateModal";
import { SceneExplorerImportModal } from "./components/SceneExplorerImportModal";
import { MaintenanceModal } from "./components/MaintenanceModal";
import { computeThumbColorKey } from "./utils/thumbColor";

type SortBy = "mtime" | "name" | "size" | "duration" | "resolution" | "play_count" | "last_played" | "created" | "color";

const THUMB_SIZE_LEVELS = [
  { label: "小", width: 110 },
  { label: "中", width: 150 },
  { label: "大", width: 190 },
] as const;

export const App: React.FC = () => {
  const [videos, setVideos] = useState<VideoItem[]>([]);
  const [tags, setTags] = useState<TagItem[]>([]);
  const [folders, setFolders] = useState<FolderItem[]>([]);
  const [stats, setStats] = useState<AppStats | null>(null);
  const [initialized, setInitialized] = useState(false);

  // フィルタ & ソート
  const [search, setSearch] = useState("");
  const [selectedFolders, setSelectedFolders] = useState<string[]>([]);
  const [selectedTagIds, setSelectedTagIds] = useState<number[]>([]);
  const [tagFilterMode, setTagFilterMode] = useState<"single" | "and" | "or">(() => {
    const saved = localStorage.getItem("mv_tag_filter_mode");
    return saved === "single" || saved === "or" || saved === "and" ? saved : "and";
  });
  const [tagSort, setTagSort] = useState<"name" | "count">(() => {
    return localStorage.getItem("mv_tag_sort") === "count" ? "count" : "name";
  });
  const [untaggedOnly, setUntaggedOnly] = useState(false);
  const [sortBy, setSortBy] = useState<SortBy>("mtime");
  const [sortDir, setSortDir] = useState<"asc" | "desc">("desc");
  const [thumbLevel, setThumbLevel] = useState<number>(() => {
    const saved = Number(localStorage.getItem("mv_thumb_level_v2"));
    return Number.isInteger(saved) && saved >= 0 && saved < THUMB_SIZE_LEVELS.length
      ? saved
      : 1;
  });
  const cardWidth = THUMB_SIZE_LEVELS[thumbLevel].width;

  const [thumbMode, setThumbMode] = useState<"single" | "multi5">(() => {
    return localStorage.getItem("mv_thumb_mode") === "multi5" ? "multi5" : "single";
  });

  const [displayOptions, setDisplayOptions] = useState<CardDisplayOptions>(() => {
    try {
      const raw = localStorage.getItem("mv_card_display");
      if (raw) {
        const parsed = JSON.parse(raw);
        return {
          showFilename: parsed.showFilename ?? true,
          showMeta: parsed.showMeta ?? true,
          showTags: parsed.showTags ?? true,
          showBadges: parsed.showBadges ?? true,
        };
      }
    } catch {
      // ignore
    }
    return { showFilename: true, showMeta: true, showTags: true, showBadges: true };
  });

  const toggleDisplayOption = (key: keyof CardDisplayOptions) => {
    setDisplayOptions((prev) => {
      const next = { ...prev, [key]: !prev[key] };
      localStorage.setItem("mv_card_display", JSON.stringify(next));
      return next;
    });
  };

  // 選択状態
  const [selectedVideoIds, setSelectedVideoIds] = useState<Set<number>>(new Set());
  // フィルタ条件から外れて一覧(videos)から消えた後も、選択中・再生中動画のタグ編集を継続するためのキャッシュ
  const [retainedVideosMap, setRetainedVideosMap] = useState<Record<number, VideoItem>>({});
  const selectedVideoIdsRef = useRef<Set<number>>(selectedVideoIds);
  selectedVideoIdsRef.current = selectedVideoIds;
  const lastSelectedIndexRef = useRef<number | null>(null);
  const [inlinePlaying, setInlinePlaying] = useState<{
    video: VideoItem;
    url: string;
    startSeconds?: number;
    seekNonce: number;
  } | null>(null);
  const inlinePlayingRef = useRef(inlinePlaying);
  inlinePlayingRef.current = inlinePlaying;

  // モーダル・メニュー
  const [showTagModal, setShowTagModal] = useState(false);
  const [tagModalTargetIds, setTagModalTargetIds] = useState<number[]>([]);
  const [showDuplicateModal, setShowDuplicateModal] = useState(false);
  const [thumbModalVideo, setThumbModalVideo] = useState<VideoItem | null>(null);
  const [confirmRemoveFolder, setConfirmRemoveFolder] = useState<FolderItem | null>(null);
  const [showUpdateModal, setShowUpdateModal] = useState(false);
  const [showSceneExplorerModal, setShowSceneExplorerModal] = useState(false);
  const [showMaintenanceModal, setShowMaintenanceModal] = useState(false);
  const [appVersion, setAppVersion] = useState("1.0.0");
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [thumbVersions, setThumbVersions] = useState<Record<number, number>>({});
  const [showQuickTagPanel, setShowQuickTagPanel] = useState<boolean>(() => {
    const saved = localStorage.getItem("mv_show_quick_tag");
    return saved === null ? true : saved === "1";
  });

  // 左右パネルの幅（ドラッグで変更・永続化。右パネルは1枚表示と5枚表示で別々に保持）
  const [leftWidth, setLeftWidth] = useState<number>(() => {
    const n = Number(localStorage.getItem("mv_left_width"));
    return Number.isFinite(n) && n >= 180 && n <= 480 ? n : 268;
  });
  const calcAutoMulti5RightWidth = useCallback((leftW: number) => {
    // 5枚サムネ最適幅 (112px高さ × 16:9 × 5枚 ≒ 996px) + グリッド左右余白・スクロールバー分
    const idealMulti5MainWidth = Math.round(112 * (16 / 9) * 5) + 46;
    const available = window.innerWidth - leftW - 10 - idealMulti5MainWidth;
    return Math.max(360, Math.min(960, Math.round(available)));
  }, []);
  const [rightWidthSingle, setRightWidthSingle] = useState<number>(() => {
    const n = Number(localStorage.getItem("mv_right_width"));
    return Number.isFinite(n) && n >= 180 && n <= 1000 ? n : 260;
  });
  const [rightWidthMulti5, setRightWidthMulti5] = useState<number>(() => {
    const n = Number(localStorage.getItem("mv_right_width_multi5"));
    if (Number.isFinite(n) && n >= 180 && n <= 1000) return n;
    const savedLeft = Number(localStorage.getItem("mv_left_width"));
    const lw = Number.isFinite(savedLeft) && savedLeft >= 180 && savedLeft <= 480 ? savedLeft : 268;
    const idealMulti5MainWidth = Math.round(112 * (16 / 9) * 5) + 46;
    return Math.max(360, Math.min(960, Math.round(window.innerWidth - lw - 10 - idealMulti5MainWidth)));
  });
  const activeRightWidth = thumbMode === "multi5" ? rightWidthMulti5 : rightWidthSingle;
  const [draggingSide, setDraggingSide] = useState<"left" | "right" | null>(null);

  // 左サイドバー内のフォルダ一覧高さ（ドラッグで変更・永続化）
  const [folderListHeight, setFolderListHeight] = useState<number>(() => {
    const n = Number(localStorage.getItem("mv_folder_list_height"));
    return Number.isFinite(n) && n >= 60 && n <= 800 ? n : 160;
  });
  const [draggingFolderHeight, setDraggingFolderHeight] = useState(false);

  const startResizeFolderHeight = (e: React.MouseEvent) => {
    e.preventDefault();
    const startY = e.clientY;
    const initial = folderListHeight;
    const maxH = Math.max(160, window.innerHeight - 280);
    setDraggingFolderHeight(true);

    const onMove = (ev: MouseEvent) => {
      const dy = ev.clientY - startY;
      const next = Math.max(60, Math.min(maxH, initial + dy));
      setFolderListHeight(next);
    };

    const onUp = (ev: MouseEvent) => {
      const dy = ev.clientY - startY;
      const next = Math.max(60, Math.min(maxH, initial + dy));
      localStorage.setItem("mv_folder_list_height", String(next));
      setDraggingFolderHeight(false);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const startResize = (side: "left" | "right", e: React.MouseEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const initial = side === "left" ? leftWidth : activeRightWidth;
    const maxW = side === "right" ? 1000 : 480;
    const isMulti5Now = thumbMode === "multi5";
    setDraggingSide(side);

    const onMove = (ev: MouseEvent) => {
      const dx = ev.clientX - startX;
      const next = Math.max(
        180,
        Math.min(maxW, side === "left" ? initial + dx : initial - dx)
      );
      if (side === "left") {
        setLeftWidth(next);
      } else if (isMulti5Now) {
        setRightWidthMulti5(next);
      } else {
        setRightWidthSingle(next);
      }
    };

    const onUp = (ev: MouseEvent) => {
      const dx = ev.clientX - startX;
      const next = Math.max(
        180,
        Math.min(maxW, side === "left" ? initial + dx : initial - dx)
      );
      localStorage.setItem(
        side === "left"
          ? "mv_left_width"
          : isMulti5Now
          ? "mv_right_width_multi5"
          : "mv_right_width",
        String(next)
      );
      setDraggingSide(null);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };
  const [contextMenu, setContextMenu] = useState<{
    x: number;
    y: number;
    video: VideoItem;
  } | null>(null);

  // スキャン進捗
  const [scanProgress, setScanProgress] = useState<ScanProgress | null>(null);
  const [scanning, setScanning] = useState(false);
  const [colorProgress, setColorProgress] = useState<{ current: number; total: number } | null>(null);
  const colorComputingRef = useRef(false);

  const sortedFolders = useMemo(() => {
    const folderLabel = (p: string) =>
      p.split(/[\\/]/).filter(Boolean).pop() || p;
    return [...folders].sort((a, b) => {
      const cmp = folderLabel(a.path).localeCompare(folderLabel(b.path), "ja", {
        numeric: true,
        sensitivity: "base",
      });
      return cmp !== 0
        ? cmp
        : a.path.localeCompare(b.path, "ja", {
            numeric: true,
            sensitivity: "base",
          });
    });
  }, [folders]);

  const sortedTags = useMemo(() => {
    const copy = [...tags];
    if (tagSort === "count") {
      copy.sort(
        (a, b) =>
          b.count - a.count ||
          a.name.localeCompare(b.name, "ja", { numeric: true, sensitivity: "base" })
      );
    } else {
      copy.sort((a, b) =>
        a.name.localeCompare(b.name, "ja", { numeric: true, sensitivity: "base" })
      );
    }
    return copy;
  }, [tags, tagSort]);

  const tagsMap = useMemo(() => {
    const map = new Map<number, TagItem>();
    for (const t of sortedTags) map.set(t.id, t);
    return map;
  }, [sortedTags]);

  const selectedVideos = useMemo(() => {
    const byId = new Map<number, VideoItem>();
    for (const v of videos) byId.set(v.id, v);
    const list: VideoItem[] = [];
    for (const id of selectedVideoIds) {
      const found =
        byId.get(id) ??
        retainedVideosMap[id] ??
        (inlinePlaying && inlinePlaying.video.id === id ? inlinePlaying.video : undefined);
      if (found) list.push(found);
    }
    return list;
  }, [videos, selectedVideoIds, retainedVideosMap, inlinePlaying]);

  const toggleQuickTagPanel = () => {
    setShowQuickTagPanel((prev) => {
      const next = !prev;
      localStorage.setItem("mv_show_quick_tag", next ? "1" : "0");
      return next;
    });
  };

  const loadMetadata = useCallback(async () => {
    const [f, t, s] = await Promise.all([
      invoke<FolderItem[]>("list_folders"),
      invoke<TagItem[]>("list_tags"),
      invoke<AppStats>("get_stats"),
    ]);
    setFolders(f);
    setTags(t);
    setStats(s);
  }, []);

  const loadVideos = useCallback(async () => {
    const list = await invoke<VideoItem[]>("query_videos", {
      query: {
        search: search || undefined,
        tagIds: selectedTagIds.length > 0 ? selectedTagIds : undefined,
        tagMode: tagFilterMode === "or" ? "or" : "and",
        untaggedOnly,
        folderPaths: selectedFolders.length > 0 ? selectedFolders : undefined,
        sortBy,
        sortDir,
      },
    });
    setVideos(list);

    // 選択中の動画がフィルタから外れて list に含まれなくなっても、DB から最新状態を取得して編集を継続できるようにする
    const selIds = Array.from(selectedVideoIdsRef.current);
    if (selIds.length > 0) {
      const inList = new Set(list.map((v) => v.id));
      const missingIds = selIds.filter((id) => !inList.has(id));
      if (missingIds.length > 0) {
        try {
          const fetched = await invoke<VideoItem[]>("get_videos_by_ids", {
            videoIds: missingIds,
          });
          const nextMap: Record<number, VideoItem> = {};
          for (const v of fetched) nextMap[v.id] = v;
          setRetainedVideosMap(nextMap);
          setInlinePlaying((prev) => {
            if (!prev) return prev;
            const updated = nextMap[prev.video.id];
            return updated ? { ...prev, video: updated } : prev;
          });
        } catch {
          // ignore
        }
      } else {
        setRetainedVideosMap({});
      }
    } else {
      setRetainedVideosMap({});
    }
  }, [search, selectedTagIds, tagFilterMode, untaggedOnly, selectedFolders, sortBy, sortDir]);

  const refreshAll = useCallback(async () => {
    await Promise.all([loadMetadata(), loadVideos()]);
  }, [loadMetadata, loadVideos]);

  const isFirstQueryRef = useRef(true);

  useEffect(() => {
    Promise.all([loadMetadata(), loadVideos()]).finally(() => {
      setInitialized(true);
    });
    invoke<boolean>("is_scanning").then(setScanning);
    invoke<string>("get_app_version").then(setAppVersion).catch(() => {});
    // リポジトリ設定済みかつ自動チェックONならバックグラウンドで確認
    invoke<UpdateConfig>("get_update_config")
      .then((cfg) => {
        if (cfg.autoCheck && cfg.githubRepo && cfg.githubRepo.includes("/")) {
          invoke<UpdateCheckResult>("check_for_updates", { configOverride: null })
            .then(setUpdateInfo)
            .catch(() => {});
        }
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (isFirstQueryRef.current) {
      isFirstQueryRef.current = false;
      return;
    }
    const timer = setTimeout(() => {
      loadVideos();
    }, 60);
    return () => clearTimeout(timer);
  }, [loadVideos]);

  // 「色彩順」選択時に未計算のサムネイル色彩キーを一括計算して DB へ保存
  useEffect(() => {
    if (sortBy !== "color" || colorComputingRef.current) return;
    let cancelled = false;

    (async () => {
      colorComputingRef.current = true;
      try {
        const missingIds = await invoke<number[]>("list_videos_missing_thumb_color");
        if (cancelled || missingIds.length === 0) return;

        const total = missingIds.length;
        setColorProgress({ current: 0, total });

        let cursor = 0;
        let doneCount = 0;
        const batch: Array<[number, number]> = [];
        const CONCURRENCY = 12;

        const flushBatch = async () => {
          if (batch.length === 0) return;
          const toSave = batch.splice(0, batch.length);
          await invoke("save_thumb_colors", { items: toSave });
        };

        const worker = async () => {
          while (!cancelled) {
            const idx = cursor++;
            if (idx >= missingIds.length) break;
            const id = missingIds[idx];
            const key = await computeThumbColorKey(id);
            if (key !== null) {
              batch.push([id, key]);
            }
            doneCount += 1;
            if (batch.length >= 60) {
              await flushBatch();
            }
            if (doneCount % 12 === 0 || doneCount === total) {
              setColorProgress({ current: doneCount, total });
            }
          }
        };

        await Promise.all(Array.from({ length: CONCURRENCY }, () => worker()));
        if (!cancelled) {
          await flushBatch();
          await loadVideos();
        }
      } catch {
        // ignore
      } finally {
        colorComputingRef.current = false;
        setColorProgress(null);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [sortBy, loadVideos]);

  // スキャン進捗・タグ同期イベントを購読
  useEffect(() => {
    let lastRefreshAt = 0;
    const unlistenScan = listen<ScanProgress>("scan-progress", (event) => {
      const p = event.payload;
      setScanProgress(p);
      setScanning(!p.done);
      const now = Date.now();
      if (p.done || now - lastRefreshAt > 1200) {
        lastRefreshAt = now;
        refreshAll();
      }
    });

    const unlistenThumb = listen<number>("thumbnail-updated", (event) => {
      const vid = event.payload;
      setThumbVersions((prev) => ({ ...prev, [vid]: Date.now() }));
      setVideos((prev) =>
        prev.map((v) => (v.id === vid ? { ...v, thumbReady: true } : v))
      );
    });

    const unlistenPlayCount = listen<[number, number]>("play-count-updated", (event) => {
      const [vid, newCount] = event.payload;
      setVideos((prev) =>
        prev.map((v) => (v.id === vid ? { ...v, playCount: newCount } : v))
      );
    });

    const unlistenTags = listen("tags-updated", () => {
      refreshAll();
    });

    return () => {
      unlistenScan.then((f) => f());
      unlistenThumb.then((f) => f());
      unlistenPlayCount.then((f) => f());
      unlistenTags.then((f) => f());
    };
  }, [refreshAll]);

  // コンテキストメニュー外クリックで閉じる
  useEffect(() => {
    const close = () => setContextMenu(null);
    window.addEventListener("click", close);
    return () => window.removeEventListener("click", close);
  }, []);

  const handleAddFolder = async () => {
    const selected = await openDialog({
      directory: true,
      multiple: false,
      title: "動画が入っているフォルダを選択",
    });
    if (typeof selected === "string" && selected) {
      await invoke("add_folder", { path: selected, autoScan: true });
      setScanning(true);
      await loadMetadata();
    }
  };

  const handleScanAll = async () => {
    const started = await invoke<boolean>("scan_all_folders", {
      priorityFolder: selectedFolders[0] ?? null,
    });
    if (started) setScanning(true);
  };

  const handleStartDuplicateAnalysis = async () => {
    const started = await invoke<boolean>("start_duplicate_analysis");
    if (started) setScanning(true);
  };

  const handleStartMultiThumbGen = async () => {
    const started = await invoke<boolean>("start_multi_thumb_generation", {
      priorityFolder: selectedFolders[0] ?? null,
    });
    if (started) setScanning(true);
  };

  const handleCancelScan = async () => {
    await invoke<boolean>("cancel_scan");
  };

  const handleRemoveFolder = async (folderId: number, folderPath: string) => {
    await invoke("remove_folder", { folderId, removeVideos: true });
    setSelectedFolders((prev) => prev.filter((p) => p !== folderPath));
    await refreshAll();
  };

  const handleSelectFolder = (folderPath: string, e: React.MouseEvent) => {
    if (e.shiftKey || e.ctrlKey || e.metaKey) {
      setSelectedFolders((prev) =>
        prev.includes(folderPath)
          ? prev.filter((p) => p !== folderPath)
          : [...prev, folderPath]
      );
    } else {
      setSelectedFolders((prev) =>
        prev.length === 1 && prev[0] === folderPath ? [] : [folderPath]
      );
    }
  };

  const handleChangeTagFilterMode = (mode: "single" | "and" | "or") => {
    setTagFilterMode(mode);
    localStorage.setItem("mv_tag_filter_mode", mode);
    if (mode === "single") {
      setSelectedTagIds((prev) => (prev.length > 1 ? [prev[prev.length - 1]] : prev));
    }
  };

  const handleToggleFilterTag = (tagId: number) => {
    setUntaggedOnly(false);
    if (tagFilterMode === "single") {
      setSelectedTagIds((prev) =>
        prev.length === 1 && prev[0] === tagId ? [] : [tagId]
      );
    } else {
      setSelectedTagIds((prev) =>
        prev.includes(tagId) ? prev.filter((id) => id !== tagId) : [...prev, tagId]
      );
    }
  };

  const handleSelectVideo = useCallback(
    (video: VideoItem, event: React.MouseEvent) => {
      const idx = videos.findIndex((v) => v.id === video.id);
      setSelectedVideoIds((prev) => {
        const next = new Set(prev);
        if (event.shiftKey && lastSelectedIndexRef.current !== null && idx !== -1) {
          const start = Math.min(lastSelectedIndexRef.current, idx);
          const end = Math.max(lastSelectedIndexRef.current, idx);
          for (let i = start; i <= end; i++) {
            next.add(videos[i].id);
          }
        } else if (event.ctrlKey || event.metaKey) {
          if (next.has(video.id)) next.delete(video.id);
          else next.add(video.id);
          lastSelectedIndexRef.current = idx;
        } else {
          next.clear();
          next.add(video.id);
          lastSelectedIndexRef.current = idx;
        }
        return next;
      });
    },
    [videos]
  );

  const handlePlayVideo = useCallback(
    async (video: VideoItem, startSeconds?: number) => {
      setInlinePlaying(null);
      const playlistIds = videos.map((v) => v.id);
      await invoke("open_player_window", {
        videoId: video.id,
        playlistIds,
        startSeconds: startSeconds ?? null,
      });
    },
    [videos]
  );

  const handleInlinePlay = useCallback(
    async (video: VideoItem, startSeconds?: number) => {
      // クイックタグパネルを自動で開き、動画を選択状態にして下部プレイヤーで再生
      setShowQuickTagPanel(true);
      localStorage.setItem("mv_show_quick_tag", "1");
      setSelectedVideoIds(new Set([video.id]));

      // すでに同じ動画をミニプレイヤーで再生中なら、URL再取得せずシーク位置だけ更新
      const cur = inlinePlayingRef.current;
      if (cur && cur.video.id === video.id && cur.url) {
        setInlinePlaying({
          video,
          url: cur.url,
          startSeconds,
          seekNonce: Date.now(),
        });
        return;
      }

      try {
        const url = await invoke<string>("get_inline_playback_url", {
          videoId: video.id,
        });
        setInlinePlaying({
          video,
          url,
          startSeconds,
          seekNonce: Date.now(),
        });
      } catch {
        setInlinePlaying(null);
      }
    },
    []
  );

  const handleDeleteSelected = async () => {
    if (selectedVideoIds.size === 0) return;
    const ids = Array.from(selectedVideoIds);
    const idSet = new Set(ids);
    await invoke("delete_videos", {
      videoIds: ids,
      useTrash: true,
      transferTagsTo: null,
    });
    setVideos((prev) => prev.filter((v) => !idSet.has(v.id)));
    setSelectedVideoIds(new Set());
    void loadMetadata();
  };

  const handleRefreshThumbnails = async (videoIds: number[]) => {
    if (videoIds.length === 0) return;
    await invoke("refresh_video_thumbnails", { videoIds });
    await refreshAll();
  };

  return (
    <div className="app-shell">
      {/* 左サイドバー */}
      <aside className="sidebar" style={{ width: leftWidth }}>
        <div className="sidebar-scroll">
          {/* アクション */}
          <div className="sidebar-section">
            <div style={{ display: "flex", gap: 6 }}>
              {scanning ? (
                <button
                  className="btn btn-danger btn-sm"
                  style={{ flex: 1 }}
                  onClick={handleCancelScan}
                  title="スキャンを安全に中断します（次回再スキャンで続きから再開）"
                >
                  <X size={13} /> スキャン中断
                </button>
              ) : (
                <button
                  className="btn btn-sm"
                  style={{ flex: 1 }}
                  onClick={handleScanAll}
                  disabled={folders.length === 0}
                >
                  <RefreshCw size={13} /> 再スキャン
                </button>
              )}
              <button
                className="btn btn-sm"
                style={{ flex: 1 }}
                onClick={() => setShowDuplicateModal(true)}
                title="解像度違いでも同じ内容の重複動画を検出"
              >
                <Copy size={13} /> 重複検出
              </button>
            </div>
          </div>

          {/* フォルダ一覧 */}
          <div className="sidebar-section">
            <div className="section-header">
              <span>フォルダ</span>
              <button
                className="btn btn-sm"
                style={{ padding: "1px 6px", fontSize: 10 }}
                onClick={handleAddFolder}
                title="監視フォルダを追加"
              >
                <FolderPlus size={11} /> 追加
              </button>
            </div>
            <div
              className="sidebar-folders-list"
              style={{ height: folderListHeight, maxHeight: "none" }}
            >
              <div
                className={`nav-item ${selectedFolders.length === 0 ? "active" : ""}`}
                onClick={() => setSelectedFolders([])}
              >
                <Layers size={14} />
                <span className="nav-item-label">すべての動画</span>
                <span className="nav-count">{stats?.totalVideos ?? 0}</span>
              </div>
              {sortedFolders.map((folder) => {
                const name = folder.path.split(/[\\/]/).filter(Boolean).pop() || folder.path;
                const isSelected = selectedFolders.includes(folder.path);
                return (
                  <div
                    key={folder.id}
                    className={`nav-item ${isSelected ? "active" : ""}`}
                    onClick={(e) => handleSelectFolder(folder.path, e)}
                    title={`${folder.path}\n（Shift+クリックで複数選択）`}
                  >
                    <FolderOpen size={14} />
                    <span className="nav-item-label">{name}</span>
                    <span className="nav-count">{folder.videoCount}</span>
                    <button
                      className="btn-icon"
                      title="監視フォルダから外す（実ファイルは消えません）"
                      onClick={(e) => {
                        e.stopPropagation();
                        setConfirmRemoveFolder(folder);
                      }}
                    >
                      <X size={12} />
                    </button>
                  </div>
                );
              })}
            </div>
          </div>

          {/* フォルダとタグの高さリサイズハンドル */}
          <div
            className={`panel-resizer-h ${draggingFolderHeight ? "dragging" : ""}`}
            style={{ margin: "-6px -4px" }}
            onMouseDown={startResizeFolderHeight}
            onDoubleClick={() => {
              setFolderListHeight(160);
              localStorage.setItem("mv_folder_list_height", "160");
            }}
            title="ドラッグでフォルダとタグの高さを調整（ダブルクリックで初期高さに戻す）"
          />

          {/* タグ一覧（ここだけ独立スクロール） */}
          <div className="sidebar-tags-section">
            <div className="section-header">
              <span>タグ ({sortedTags.length})</span>
              <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                <button
                  className="btn btn-sm"
                  style={{ padding: "1px 5px", fontSize: 10 }}
                  onClick={() => {
                    const next = tagSort === "name" ? "count" : "name";
                    setTagSort(next);
                    localStorage.setItem("mv_tag_sort", next);
                  }}
                  title="タグの並び順を切替（名前順 / 件数順）"
                >
                  {tagSort === "name" ? "名前順" : "件数順"}
                </button>
                <button
                  className="btn-icon"
                  title="タグを管理・作成"
                  onClick={() => {
                    setTagModalTargetIds([]);
                    setShowTagModal(true);
                  }}
                >
                  <SlidersHorizontal size={12} />
                </button>
              </div>
            </div>

            <div style={{ display: "flex", gap: 3, alignItems: "center" }}>
              {(
                [
                  { id: "single", label: "シングル", title: "1件のみ選択（クリックで切替）" },
                  { id: "and", label: "AND", title: "複数選択（選んだタグをすべて含む動画）" },
                  { id: "or", label: "OR", title: "複数選択（選んだタグのいずれかを含む動画）" },
                ] as const
              ).map((m) => (
                <button
                  key={m.id}
                  type="button"
                  className={`btn btn-sm ${tagFilterMode === m.id ? "btn-primary" : ""}`}
                  style={{ flex: 1, justifyContent: "center", padding: "2px 4px", fontSize: 10.5 }}
                  onClick={() => handleChangeTagFilterMode(m.id)}
                  title={m.title}
                >
                  {m.label}
                </button>
              ))}
            </div>

            <div className="sidebar-tags-list">
              <button
                type="button"
                className={`sidebar-tag-chip ${untaggedOnly ? "active" : ""}`}
                onClick={() => {
                  setSelectedTagIds([]);
                  setUntaggedOnly((v) => !v);
                }}
              >
                <Tag size={11} />
                <span>未設定</span>
              </button>

              {sortedTags.map((tag) => {
                const active = selectedTagIds.includes(tag.id);
                return (
                  <button
                    type="button"
                    key={tag.id}
                    className={`sidebar-tag-chip ${active ? "active" : ""}`}
                    style={
                      active
                        ? { borderColor: tag.color, background: `${tag.color}33` }
                        : undefined
                    }
                    onClick={() => handleToggleFilterTag(tag.id)}
                    title={`${tag.name} (${tag.count}件)`}
                  >
                    <span
                      className="tag-dot"
                      style={{ background: tag.color, width: 7, height: 7 }}
                    />
                    <span>
                      {tag.name}({tag.count})
                    </span>
                  </button>
                );
              })}
            </div>

            {(selectedTagIds.length > 0 || untaggedOnly) && (
              <button
                className="btn btn-sm"
                onClick={() => {
                  setSelectedTagIds([]);
                  setUntaggedOnly(false);
                }}
              >
                タグ絞り込みをクリア
              </button>
            )}
          </div>

          {/* オンラインアップデート・設定 */}
          <div className="sidebar-section" style={{ paddingTop: 8, borderTop: "1px solid var(--border)" }}>
            <div style={{ display: "flex", gap: 6 }}>
              <button
                className={`btn ${updateInfo?.updateAvailable ? "btn-primary" : ""}`}
                style={{ flex: 1 }}
                onClick={() => setShowUpdateModal(true)}
              >
                <Download size={13} />
                {updateInfo?.updateAvailable
                  ? `更新あり (${updateInfo.latestVersion})`
                  : `アップデート (v${appVersion})`}
              </button>
              <button
                className="btn"
                style={{ padding: "6px 8px" }}
                onClick={() => setShowMaintenanceModal(true)}
                title="設定・メンテナンス（キャッシュ削除 / SceneExplorer 取込）"
              >
                <Settings size={14} />
              </button>
            </div>
          </div>
        </div>
      </aside>

      {/* 左パネル リサイズハンドル */}
      <div
        className={`panel-resizer ${draggingSide === "left" ? "dragging" : ""}`}
        onMouseDown={(e) => startResize("left", e)}
        onDoubleClick={() => {
          setLeftWidth(268);
          localStorage.setItem("mv_left_width", "268");
        }}
        title="ドラッグで幅変更（ダブルクリックで初期幅に戻す）"
      />

      {/* メインエリア */}
      <main className="main-area">
        <header className="toolbar">
          <select
            className="select"
            style={{ padding: "4px 8px", fontSize: 11.5 }}
            value={sortBy}
            onChange={(e) => setSortBy(e.target.value as SortBy)}
          >
            <option value="mtime">更新日時順</option>
            <option value="play_count">再生回数順</option>
            <option value="last_played">最終再生日時順</option>
            <option value="name">ファイル名順</option>
            <option value="size">サイズ順</option>
            <option value="duration">再生時間順</option>
            <option value="resolution">解像度順</option>
            <option value="color">色彩順</option>
            <option value="created">登録日時順</option>
          </select>

          <button
            className="btn btn-sm"
            onClick={() => setSortDir((d) => (d === "desc" ? "asc" : "desc"))}
            title="昇順 / 降順を切替"
          >
            {sortDir === "desc" ? <ArrowDownAZ size={13} /> : <ArrowUpAZ size={13} />}
            {sortDir === "desc" ? "降順" : "昇順"}
          </button>

          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: 3,
              fontSize: 11,
              color: "var(--text-muted)",
            }}
          >
            <button
              className={`btn btn-sm ${displayOptions.showFilename ? "btn-primary" : ""}`}
              style={{ padding: "3px 6px" }}
              onClick={() => toggleDisplayOption("showFilename")}
              title="サムネイル下にファイル名を表示/非表示"
            >
              名前
            </button>
            <button
              className={`btn btn-sm ${displayOptions.showMeta ? "btn-primary" : ""}`}
              style={{ padding: "3px 6px" }}
              onClick={() => toggleDisplayOption("showMeta")}
              title="再生回数・時間・解像度・サイズを表示/非表示"
            >
              情報
            </button>
            <button
              className={`btn btn-sm ${displayOptions.showTags ? "btn-primary" : ""}`}
              style={{ padding: "3px 6px" }}
              onClick={() => toggleDisplayOption("showTags")}
              title="サムネイルのフォルダ・タグを表示/非表示"
            >
              タグ
            </button>
          </div>

          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: 3,
              fontSize: 11,
              color: "var(--text-muted)",
            }}
          >
            {THUMB_SIZE_LEVELS.map((lv, idx) => (
              <button
                key={lv.label}
                className={`btn btn-sm ${
                  thumbMode === "single" && thumbLevel === idx ? "btn-primary" : ""
                }`}
                style={{ padding: "3px 6px", minWidth: 28 }}
                onClick={() => {
                  setThumbMode("single");
                  localStorage.setItem("mv_thumb_mode", "single");
                  setThumbLevel(idx);
                  localStorage.setItem("mv_thumb_level_v2", String(idx));
                }}
                title={`1枚サムネイル表示（サイズ: ${lv.label}）`}
              >
                {lv.label}
              </button>
            ))}
            <button
              className={`btn btn-sm ${thumbMode === "multi5" ? "btn-primary" : ""}`}
              style={{ padding: "3px 6px" }}
              onClick={() => {
                setThumbMode("multi5");
                localStorage.setItem("mv_thumb_mode", "multi5");
                if (!localStorage.getItem("mv_right_width_multi5")) {
                  setRightWidthMulti5(calcAutoMulti5RightWidth(leftWidth));
                }
              }}
              title="1動画につき5シーンのサムネイルを横並び表示"
            >
              5枚
            </button>
            {thumbMode === "multi5" && (
              <button
                className="btn btn-sm"
                style={{ padding: "3px 6px" }}
                disabled={scanning || folders.length === 0}
                onClick={handleStartMultiThumbGen}
                title="未生成の5枚サムネイルをバックグラウンドで一括生成（表示中フォルダ優先）"
              >
                一括生成
              </button>
            )}
          </div>

          <button
            className={`btn btn-sm ${showQuickTagPanel ? "btn-primary" : ""}`}
            style={{ marginLeft: "auto", padding: "3px 7px" }}
            onClick={toggleQuickTagPanel}
            title="右側のクイックタグ付与パネルを表示/非表示"
          >
            <Tag size={12} /> タグパネル
          </button>
        </header>

        {/* 複数選択ツールバー */}
        {selectedVideoIds.size > 0 && (
          <div className="selection-bar">
            <strong>{selectedVideoIds.size}件を選択中</strong>
            <button
              className="btn btn-sm btn-primary"
              onClick={() => {
                setTagModalTargetIds(Array.from(selectedVideoIds));
                setShowTagModal(true);
              }}
            >
              <Tag size={12} /> タグを付与 / 解除
            </button>
            <button
              className="btn btn-sm"
              onClick={() => handleRefreshThumbnails(Array.from(selectedVideoIds))}
              title="選択中動画の1枚・5枚サムネイルと動画情報を最新化"
            >
              <RefreshCw size={12} /> サムネ再生成
            </button>
            <button
              className="btn btn-sm btn-danger"
              onClick={handleDeleteSelected}
            >
              <Trash2 size={12} /> ゴミ箱へ移動
            </button>
            <button
              className="btn btn-sm"
              style={{ marginLeft: "auto" }}
              onClick={() => setSelectedVideoIds(new Set())}
            >
              選択解除
            </button>
          </div>
        )}

        {/* 動画一覧（仮想スクロール） */}
        {!initialized ? (
          <div className="empty-state" />
        ) : videos.length === 0 ? (
          <div className="empty-state">
            <Film size={44} color="#475569" />
            <div style={{ fontSize: 16, fontWeight: 700, color: "var(--text-primary)" }}>
              {folders.length === 0
                ? "動画フォルダを追加して始めましょう"
                : "条件に一致する動画がありません"}
            </div>
            <div style={{ maxWidth: 420, lineHeight: 1.6 }}>
              {folders.length === 0
                ? "左上の「フォルダを追加」から動画フォルダを選ぶと、サムネイルと動画情報を並列で高速生成します。"
                : "検索キーワードやタグ絞り込み条件を変更してみてください。"}
            </div>
            {folders.length === 0 && (
              <button className="btn btn-primary" onClick={handleAddFolder}>
                <FolderPlus size={14} /> フォルダを追加
              </button>
            )}
          </div>
        ) : (
          <VirtualVideoGrid
            videos={videos}
            tagsMap={tagsMap}
            thumbVersions={thumbVersions}
            cardWidth={cardWidth}
            thumbMode={thumbMode}
            displayOptions={displayOptions}
            selectedIds={selectedVideoIds}
            onSelect={handleSelectVideo}
            onInlinePlay={handleInlinePlay}
            onPlay={handlePlayVideo}
            onContextMenu={(video, e) => {
              if (!selectedVideoIds.has(video.id)) {
                setSelectedVideoIds(new Set([video.id]));
              }
              setContextMenu({ x: e.clientX, y: e.clientY, video });
            }}
          />
        )}

        {/* ステータスバー */}
        <footer className="status-bar">
          <div style={{ display: "flex", gap: 14, alignItems: "center" }}>
            <span>
              表示: <strong>{videos.length}</strong> / 全{" "}
              <strong>{stats?.totalVideos ?? 0}</strong> 本
            </span>
            <span>合計容量: {formatBytes(stats?.totalSize ?? 0)}</span>
            <span>
              重複解析済: {stats?.phashReadyCount ?? 0} / {stats?.totalVideos ?? 0}
            </span>
            {stats && !stats.ffmpegAvailable && (
              <span style={{ color: "#f87171" }}>
                ⚠ FFmpeg が見つかりません（サムネ・重複検知に必要）
              </span>
            )}
          </div>

          {colorProgress && !scanning ? (
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span style={{ color: "#93c5fd" }}>
                色彩解析中 ({colorProgress.current} / {colorProgress.total})
              </span>
              <div className="progress-track" style={{ width: 160 }}>
                <div
                  className="progress-fill"
                  style={{
                    width: `${Math.round(
                      (colorProgress.current / Math.max(1, colorProgress.total)) * 100
                    )}%`,
                  }}
                />
              </div>
            </div>
          ) : scanProgress && (
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span style={{ color: scanProgress.done ? "#86efac" : "#93c5fd" }}>
                {scanProgress.message}
              </span>
              {!scanProgress.done && (
                <>
                  {scanProgress.total > 0 && (
                    <strong style={{ fontVariantNumeric: "tabular-nums", color: "#93c5fd" }}>
                      {Math.min(
                        100,
                        Math.round((scanProgress.current / scanProgress.total) * 100)
                      )}
                      %
                    </strong>
                  )}
                  <div className="progress-track">
                    {scanProgress.total === 0 ? (
                      <div className="progress-fill indeterminate" />
                    ) : (
                      <div
                        className="progress-fill"
                        style={{
                          width: `${Math.min(
                            100,
                            Math.round(
                              (scanProgress.current / scanProgress.total) * 100
                            )
                          )}%`,
                        }}
                      />
                    )}
                  </div>
                  <button
                    className="btn btn-sm btn-danger"
                    style={{ padding: "1px 6px", fontSize: 10 }}
                    onClick={handleCancelScan}
                  >
                    <X size={10} /> 中断
                  </button>
                </>
              )}
            </div>
          )}
        </footer>
      </main>

      {/* 右側 クイックタグ付与パネル */}
      {showQuickTagPanel && (
        <>
          <div
            className={`panel-resizer ${draggingSide === "right" ? "dragging" : ""}`}
            onMouseDown={(e) => startResize("right", e)}
            onDoubleClick={() => {
              if (thumbMode === "multi5") {
                const autoW = calcAutoMulti5RightWidth(leftWidth);
                setRightWidthMulti5(autoW);
                localStorage.removeItem("mv_right_width_multi5");
              } else {
                setRightWidthSingle(260);
                localStorage.setItem("mv_right_width", "260");
              }
            }}
            title="ドラッグで幅変更（ダブルクリックで初期幅に戻す）"
          />
          <QuickTagPanel
            tags={sortedTags}
            selectedVideos={selectedVideos}
            thumbVersions={thumbVersions}
            width={activeRightWidth}
            search={search}
            onSearchChange={setSearch}
            inlinePlaying={inlinePlaying}
            onStopInlinePlay={() => setInlinePlaying(null)}
            onOpenWindowPlay={handlePlayVideo}
            onClose={toggleQuickTagPanel}
            onChanged={refreshAll}
          />
        </>
      )}

      {/* コンテキストメニュー */}
      {contextMenu && (
        <div
          className="context-menu"
          style={{
            left: Math.min(contextMenu.x, window.innerWidth - 210),
            top: Math.min(contextMenu.y, window.innerHeight - 200),
          }}
          onClick={(e) => e.stopPropagation()}
        >
          <div
            className="context-item"
            onClick={() => {
              handlePlayVideo(contextMenu.video);
              setContextMenu(null);
            }}
          >
            <Play size={14} /> 固定サイズ別ウィンドウで再生
          </div>
          <div
            className="context-item"
            onClick={() => {
              const ids =
                selectedVideoIds.size > 0
                  ? Array.from(selectedVideoIds)
                  : [contextMenu.video.id];
              setTagModalTargetIds(ids);
              setShowTagModal(true);
              setContextMenu(null);
            }}
          >
            <Tag size={14} /> タグを付与 / 解除
          </div>
          <div
            className="context-item"
            onClick={() => {
              setThumbModalVideo(contextMenu.video);
              setContextMenu(null);
            }}
          >
            <ImageIcon size={14} /> サムネイルを差し替え...
          </div>
          <div
            className="context-item"
            onClick={() => {
              const ids =
                selectedVideoIds.size > 0
                  ? Array.from(selectedVideoIds)
                  : [contextMenu.video.id];
              setContextMenu(null);
              handleRefreshThumbnails(ids);
            }}
          >
            <RefreshCw size={14} /> サムネイルを再生成（1枚・5枚）
          </div>
          {contextMenu.video.playCount > 0 && (
            <div
              className="context-item"
              onClick={() => {
                invoke("reset_play_count", { videoId: contextMenu.video.id });
                setContextMenu(null);
              }}
            >
              <RefreshCw size={14} /> 再生回数をリセット ({contextMenu.video.playCount}回)
            </div>
          )}
          <div
            className="context-item"
            onClick={() => {
              invoke("open_external_player", { videoId: contextMenu.video.id });
              setContextMenu(null);
            }}
          >
            <ExternalLink size={14} /> 外部プレイヤーで開く
          </div>
          <div
            className="context-item"
            onClick={() => {
              invoke("reveal_in_explorer", { videoId: contextMenu.video.id });
              setContextMenu(null);
            }}
          >
            <FolderOpen size={14} /> エクスプローラーで表示
          </div>
          <div
            className="context-item danger"
            onClick={async () => {
              const ids =
                selectedVideoIds.size > 0
                  ? Array.from(selectedVideoIds)
                  : [contextMenu.video.id];
              const idSet = new Set(ids);
              setContextMenu(null);
              await invoke("delete_videos", {
                videoIds: ids,
                useTrash: true,
                transferTagsTo: null,
              });
              setVideos((prev) => prev.filter((v) => !idSet.has(v.id)));
              setSelectedVideoIds(new Set());
              void loadMetadata();
            }}
          >
            <Trash2 size={14} /> ゴミ箱へ移動 ({selectedVideoIds.size || 1}件)
          </div>
        </div>
      )}

      {/* タグ管理モーダル */}
      {showTagModal && (
        <TagManagerModal
          tags={sortedTags}
          targetVideoIds={tagModalTargetIds}
          onClose={() => setShowTagModal(false)}
          onChanged={refreshAll}
        />
      )}

      {/* 重複動画検出・削除モーダル */}
      {showDuplicateModal && (
        <DuplicateModal
          onClose={() => setShowDuplicateModal(false)}
          onPlay={handlePlayVideo}
          onDeleted={refreshAll}
          onStartDuplicateAnalysis={handleStartDuplicateAnalysis}
          analyzedCount={stats?.phashReadyCount ?? 0}
          totalCount={stats?.totalVideos ?? 0}
        />
      )}

      {/* フォルダ削除の確認ダイアログ */}
      {confirmRemoveFolder && (
        <div className="modal-backdrop">
          <div
            className="modal-panel modal-panel-sm"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="modal-header">
              <div className="modal-title">
                <FolderOpen size={16} />
                監視フォルダの削除確認
              </div>
              <button
                className="btn-icon"
                onClick={() => setConfirmRemoveFolder(null)}
              >
                <X size={16} />
              </button>
            </div>
            <div className="modal-body">
              <div style={{ lineHeight: 1.6 }}>
                以下のフォルダを監視対象から削除しますか？
              </div>
              <div
                style={{
                  padding: "8px 10px",
                  background: "var(--bg-panel)",
                  border: "1px solid var(--border)",
                  borderRadius: 6,
                  fontSize: 12,
                  wordBreak: "break-all",
                }}
              >
                <strong>{confirmRemoveFolder.path}</strong>
                <div style={{ fontSize: 11, color: "var(--text-muted)", marginTop: 4 }}>
                  登録動画数: {confirmRemoveFolder.videoCount}件
                </div>
              </div>
              <div style={{ fontSize: 11, color: "var(--text-secondary)" }}>
                ※アプリ内の登録一覧とタグ紐付けのみ削除されます。PC 上の動画ファイル本体は削除されません。
              </div>
            </div>
            <div className="modal-footer">
              <button
                className="btn"
                onClick={() => setConfirmRemoveFolder(null)}
              >
                キャンセル
              </button>
              <button
                className="btn btn-danger"
                onClick={async () => {
                  const target = confirmRemoveFolder;
                  setConfirmRemoveFolder(null);
                  await handleRemoveFolder(target.id, target.path);
                }}
              >
                <Trash2 size={14} /> 監視から削除する
              </button>
            </div>
          </div>
        </div>
      )}

      {/* サムネイル差し替えモーダル */}
      {thumbModalVideo && (
        <ThumbnailModal
          video={thumbModalVideo}
          initialVersion={thumbVersions[thumbModalVideo.id]}
          onClose={() => setThumbModalVideo(null)}
          onUpdated={(vid) =>
            setThumbVersions((prev) => ({ ...prev, [vid]: Date.now() }))
          }
        />
      )}

      {/* オンラインアップデートモーダル */}
      {showUpdateModal && (
        <UpdateModal
          currentVersion={appVersion}
          initialResult={updateInfo}
          onClose={() => setShowUpdateModal(false)}
          onChecked={setUpdateInfo}
        />
      )}

      {/* SceneExplorer インポートモーダル */}
      {showSceneExplorerModal && (
        <SceneExplorerImportModal
          onClose={() => setShowSceneExplorerModal(false)}
          onImported={refreshAll}
        />
      )}

      {/* 設定・メンテナンスモーダル */}
      {showMaintenanceModal && (
        <MaintenanceModal
          onClose={() => setShowMaintenanceModal(false)}
          onOpenSceneExplorer={() => {
            setShowMaintenanceModal(false);
            setShowSceneExplorerModal(true);
          }}
        />
      )}
    </div>
  );
};
