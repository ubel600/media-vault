/**
 * リアルタイム fMP4 ストリーム (/stream/<id>?t=...) を
 * MediaSource Extensions (MSE) 経由で <video> に流し込むヘルパー。
 * Chromium / WebView2 の通常の <video src> では再生できない
 * Content-Length なしの empty_moov fMP4 を確実に再生する。
 */

export const isRealtimeStreamUrl = (url: string): boolean => url.includes("/stream/");

export const buildRealtimeStreamUrl = (
  baseUrl: string,
  startSec: number,
  nonce: number
): string => {
  const clean = baseUrl.split("?")[0];
  return `${clean}?t=${Math.max(0, startSec).toFixed(2)}&n=${nonce}`;
};

function waitForUpdateEnd(sb: SourceBuffer): Promise<void> {
  if (!sb.updating) return Promise.resolve();
  return new Promise((resolve) => {
    const onEnd = () => {
      sb.removeEventListener("updateend", onEnd);
      sb.removeEventListener("error", onEnd);
      resolve();
    };
    sb.addEventListener("updateend", onEnd, { once: true });
    sb.addEventListener("error", onEnd, { once: true });
  });
}

function sleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    if (signal.aborted) {
      resolve();
      return;
    }
    const timer = window.setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      window.clearTimeout(timer);
      resolve();
    };
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

function resolveSupportedMime(headerMime: string | null): string | null {
  const candidates = [
    headerMime,
    'video/mp4; codecs="avc1.42E029, mp4a.40.2"',
    'video/mp4; codecs="avc1.42E01E, mp4a.40.2"',
    'video/mp4; codecs="avc1.42E029"',
    'video/mp4; codecs="avc1.42E01E"',
  ].filter((v): v is string => Boolean(v));

  for (const mime of candidates) {
    if (MediaSource.isTypeSupported(mime)) {
      return mime;
    }
  }
  return null;
}

export function attachRealtimeStream(
  video: HTMLVideoElement,
  streamUrl: string,
  onError?: (message: string) => void
): () => void {
  let cancelled = false;
  const abortController = new AbortController();
  let objectUrl: string | null = null;
  let mediaSource: MediaSource | null = null;

  const cleanup = () => {
    if (cancelled) return;
    cancelled = true;
    abortController.abort();
    try {
      if (mediaSource && mediaSource.readyState === "open") {
        mediaSource.endOfStream();
      }
    } catch {
      // ignore
    }
    try {
      video.pause();
      video.removeAttribute("src");
      video.load();
    } catch {
      // ignore
    }
    if (objectUrl) {
      URL.revokeObjectURL(objectUrl);
      objectUrl = null;
    }
  };

  if (typeof MediaSource === "undefined") {
    onError?.("この環境ではリアルタイムストリーミング再生 (MSE) がサポートされていません。");
    return cleanup;
  }

  (async () => {
    try {
      const res = await fetch(streamUrl, {
        signal: abortController.signal,
        cache: "no-store",
      });
      if (cancelled) return;
      if (!res.ok) {
        const detail = (await res.text().catch(() => "")).trim();
        onError?.(
          detail
            ? `リアルタイム変換エラー: ${detail}`
            : `リアルタイム変換の開始に失敗しました (HTTP ${res.status})`
        );
        return;
      }
      if (!res.body) {
        onError?.("ストリーム応答の読み込みに失敗しました。");
        return;
      }

      const mime = resolveSupportedMime(res.headers.get("X-Stream-Codecs"));
      if (!mime) {
        onError?.("再生用コーデックの初期化に失敗しました。");
        return;
      }

      mediaSource = new MediaSource();
      objectUrl = URL.createObjectURL(mediaSource);

      const sourceOpenPromise = new Promise<void>((resolve, reject) => {
        if (!mediaSource) {
          reject(new Error("MediaSource 初期化失敗"));
          return;
        }
        const onOpen = () => {
          mediaSource?.removeEventListener("sourceopen", onOpen);
          resolve();
        };
        mediaSource.addEventListener("sourceopen", onOpen, { once: true });
      });

      video.src = objectUrl;
      await sourceOpenPromise;
      if (cancelled || !mediaSource || mediaSource.readyState !== "open") return;

      const sb = mediaSource.addSourceBuffer(mime);
      sb.mode = "segments";

      const reader = res.body.getReader();
      let startedPlay = false;

      while (!cancelled) {
        // 先読みバッファが25秒以上溜まっていたら少し待ってメモリ消費を抑える
        while (!cancelled && sb.buffered.length > 0) {
          const end = sb.buffered.end(sb.buffered.length - 1);
          if (end - video.currentTime < 25) break;
          await sleep(150, abortController.signal);
        }
        if (cancelled) break;

        const { value, done } = await reader.read();
        if (cancelled) break;
        if (done) {
          await waitForUpdateEnd(sb);
          if (!cancelled && mediaSource && mediaSource.readyState === "open") {
            try {
              mediaSource.endOfStream();
            } catch {
              // ignore
            }
          }
          break;
        }

        if (!value || value.byteLength === 0) continue;

        await waitForUpdateEnd(sb);
        if (cancelled || !mediaSource || mediaSource.readyState !== "open") break;

        // 再生済み30秒以前の古いバッファを自動解放（長尺動画での QuotaExceededError 対策）
        if (sb.buffered.length > 0) {
          const start = sb.buffered.start(0);
          const removeTo = video.currentTime - 25;
          if (removeTo - start > 5) {
            try {
              sb.remove(start, removeTo);
              await waitForUpdateEnd(sb);
            } catch {
              // ignore
            }
          }
        }

        if (cancelled || !mediaSource || mediaSource.readyState !== "open") break;

        try {
          sb.appendBuffer(value);
          await waitForUpdateEnd(sb);
        } catch (err) {
          if (cancelled) break;
          // QuotaExceededError の場合は古いバッファを強めに掃除してリトライ
          if (
            err instanceof DOMException &&
            err.name === "QuotaExceededError" &&
            sb.buffered.length > 0
          ) {
            try {
              const start = sb.buffered.start(0);
              const removeTo = Math.max(start + 1, video.currentTime - 5);
              if (removeTo > start) {
                sb.remove(start, removeTo);
                await waitForUpdateEnd(sb);
                sb.appendBuffer(value);
                await waitForUpdateEnd(sb);
                continue;
              }
            } catch {
              // fall through
            }
          }
          onError?.(`ストリーム再生エラー: ${String(err)}`);
          break;
        }

        if (!startedPlay && sb.buffered.length > 0) {
          startedPlay = true;
          video.play().catch(() => {});
        }
      }
    } catch (err) {
      if (cancelled || abortController.signal.aborted) return;
      onError?.(`ストリーム接続エラー: ${String(err)}`);
    }
  })();

  return cleanup;
}
