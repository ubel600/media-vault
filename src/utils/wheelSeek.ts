/**
 * プレイヤー領域のマウス位置からホイールシークのステップを計算する共通ヘルパー
 * - 左半分 (relX < 0.5): 上から 120秒 / 30秒 / 10秒 / 3秒
 * - 右半分 (relX >= 0.5): 上から 10% / 5% / 3% / 1%（秒数も併記）
 * - Shift 押下時: 1秒
 */

const LEFT_SECONDS = [120, 30, 10, 3] as const;
const RIGHT_PERCENTS = [10, 5, 3, 1] as const;

export interface WheelSeekStep {
  seconds: number;
  percent: number | null;
  hoverLabel: string;
}

export function calcWheelSeekStep(
  clientX: number,
  clientY: number,
  rect: DOMRect,
  totalDurationSec: number,
  shiftKey: boolean
): WheelSeekStep {
  if (shiftKey) {
    return {
      seconds: 1,
      percent: null,
      hoverLabel: "±1秒 (Shift)",
    };
  }

  const relX = rect.width > 0 ? Math.max(0, Math.min(0.9999, (clientX - rect.left) / rect.width)) : 0;
  const relY = rect.height > 0 ? Math.max(0, Math.min(0.9999, (clientY - rect.top) / rect.height)) : 0;
  const row = Math.min(3, Math.floor(relY * 4));

  if (relX < 0.5) {
    const sec = LEFT_SECONDS[row];
    return {
      seconds: sec,
      percent: null,
      hoverLabel: `±${sec}秒`,
    };
  }

  const pct = RIGHT_PERCENTS[row];
  const sec = totalDurationSec > 0 ? Math.max(1, Math.round(totalDurationSec * (pct / 100))) : 1;
  return {
    seconds: sec,
    percent: pct,
    hoverLabel: `±${pct}% (${sec}秒)`,
  };
}
