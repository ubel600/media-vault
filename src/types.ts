export interface VideoItem {
  id: number;
  path: string;
  filename: string;
  folderPath: string;
  size: number;
  mtime: number;
  durationMs: number;
  width: number;
  height: number;
  codec: string;
  bitrate: number;
  thumbReady: boolean;
  thumbFailed: boolean;
  phashReady: boolean;
  playCount: number;
  lastPlayedAt: number;
  tags: number[];
  createdAt: number;
}

export interface TagItem {
  id: number;
  name: string;
  color: string;
  count: number;
}

export interface FolderItem {
  id: number;
  path: string;
  videoCount: number;
}

export interface DuplicateItem {
  video: VideoItem;
  distanceToBest: number;
  similarityPercent: number;
  frameScore: number;
  colorScore: number;
  sequenceScore: number;
}

export interface DuplicateGroup {
  groupId: number;
  items: DuplicateItem[];
  totalReclaimableBytes: number;
}

export interface ScanProgress {
  phase: string;
  current: number;
  total: number;
  message: string;
  done: boolean;
}

export interface CardDisplayOptions {
  showFilename: boolean;
  showMeta: boolean;
  showTags: boolean;
  showBadges: boolean;
}

export interface VideoQuery {
  search?: string;
  tagIds?: number[];
  tagMode?: "and" | "or";
  untaggedOnly?: boolean;
  folderPath?: string;
  folderPaths?: string[];
  sortBy?: "mtime" | "name" | "size" | "duration" | "resolution" | "play_count" | "last_played" | "created" | "color";
  sortDir?: "asc" | "desc";
}

export interface PlayerSizeConfig {
  width: number;
  height: number;
  alwaysOnTop: boolean;
}

export interface PlayVideoPayload {
  video: VideoItem;
  playbackUrl: string;
  needsTranscode: boolean;
  playlistIds: number[];
  startSeconds?: number | null;
}

export interface AppStats {
  totalVideos: number;
  totalSize: number;
  totalTags: number;
  phashReadyCount: number;
  thumbReadyCount: number;
  ffmpegAvailable: boolean;
}

export interface UpdateConfig {
  githubRepo: string;
  githubToken?: string | null;
  autoCheck: boolean;
}

export interface UpdateCheckResult {
  currentVersion: string;
  latestVersion: string;
  updateAvailable: boolean;
  releaseNotes: string;
  releaseUrl: string;
  publishedAt: string;
  downloadUrl: string;
  assetName: string;
  assetSize: number;
}

export interface SceneExplorerPaths {
  dbPath: string;
  scexdPath: string;
}

export interface SceneExplorerImportResult {
  seFilesCount: number;
  seTaggedLinksCount: number;
  tagsFound: number;
  tagsCreated: number;
  matchedVideos: number;
  tagLinksAdded: number;
  playCountsUpdated: number;
  unmatchedVideos: number;
}

export interface CacheStats {
  totalThumbFiles: number;
  totalThumbBytes: number;
  orphanThumbFiles: number;
  orphanThumbBytes: number;
  transcodedFiles: number;
  transcodedBytes: number;
}

export interface CacheCleanupResult {
  deletedFiles: number;
  freedBytes: number;
}

export interface TagSuggestion {
  tagId: number;
  name: string;
  color: string;
  score: number;
  reason: string;
}

export const TAG_COLORS = [
  "#3b82f6",
  "#8b5cf6",
  "#ec4899",
  "#ef4444",
  "#f97316",
  "#eab308",
  "#22c55e",
  "#14b8a6",
  "#06b6d4",
  "#64748b",
];

export const PLAYER_SIZE_PRESETS = [
  { label: "640×360 (小 16:9)", width: 640, height: 360 },
  { label: "960×540 (標準 16:9)", width: 960, height: 540 },
  { label: "1280×720 (大 16:9)", width: 1280, height: 720 },
  { label: "800×800 (正方形 縦動画向け)", width: 800, height: 800 },
  { label: "540×960 (縦長 9:16)", width: 540, height: 960 },
];

export function thumbUrl(id: number, version?: number): string {
  return version
    ? `http://thumb.localhost/${id}.jpg?v=${version}`
    : `http://thumb.localhost/${id}.jpg`;
}

export function multiThumbUrl(id: number, slot: number, version?: number): string {
  return version
    ? `http://thumb.localhost/multi/${id}/${slot}.jpg?v=${version}`
    : `http://thumb.localhost/multi/${id}/${slot}.jpg`;
}

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / Math.pow(1024, idx);
  return `${val >= 100 || idx === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
}

export function formatDuration(ms: number): string {
  if (!ms || ms <= 0) return "--:--";
  const totalSec = Math.floor(ms / 1000);
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  if (h > 0) {
    return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  }
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function resolutionBadge(w: number, h: number): string {
  if (!w || !h) return "";
  const maxDim = Math.max(w, h);
  if (maxDim >= 3840) return "4K";
  if (maxDim >= 2560) return "2K";
  if (maxDim >= 1920) return "1080p";
  if (maxDim >= 1280) return "720p";
  if (maxDim >= 854) return "480p";
  return `${w}×${h}`;
}
