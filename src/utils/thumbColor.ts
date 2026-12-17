import { thumbUrl } from "../types";

/**
 * サムネイル画像から HSV ベースの色彩ソートキー (0.0〜350.0) を高速計算する。
 * - 無彩色（黒・灰・白）: 0.0〜100.0（明度順）
 * - 有彩色: 100.0〜350.0（赤→橙→黄→緑→青→紫の24色相バケット＋同色相内は明度順）
 */
function rgbToHsv(r: number, g: number, b: number): [number, number, number] {
  const rf = r / 255;
  const gf = g / 255;
  const bf = b / 255;
  const max = Math.max(rf, gf, bf);
  const min = Math.min(rf, gf, bf);
  const d = max - min;

  let h = 0;
  if (d > 1e-5) {
    if (max === rf) {
      h = ((gf - bf) / d) % 6;
    } else if (max === gf) {
      h = (bf - rf) / d + 2;
    } else {
      h = (rf - gf) / d + 4;
    }
    h *= 60;
    if (h < 0) h += 360;
  }
  const s = max > 1e-5 ? d / max : 0;
  return [h, s, max];
}

export async function computeThumbColorKey(videoId: number): Promise<number | null> {
  try {
    const res = await fetch(thumbUrl(videoId));
    if (!res.ok) return null;
    const blob = await res.blob();
    const bitmap = await createImageBitmap(blob);

    const w = 16;
    const h = 9;
    const canvas = document.createElement("canvas");
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) {
      bitmap.close();
      return null;
    }
    ctx.drawImage(bitmap, 0, 0, w, h);
    bitmap.close();

    const data = ctx.getImageData(0, 0, w, h).data;
    const count = w * h;
    let sumS = 0;
    let sumV = 0;
    let sumSin = 0;
    let sumCos = 0;
    let weightSum = 0;

    for (let i = 0; i < count; i++) {
      const idx = i * 4;
      const [hue, sat, val] = rgbToHsv(data[idx], data[idx + 1], data[idx + 2]);
      sumS += sat;
      sumV += val;
      // 彩度と明度の積を重みにして円周平均色相を算出（黒帯や白背景の影響を抑える）
      const weight = sat * Math.max(0.15, val);
      const rad = (hue * Math.PI) / 180;
      sumSin += Math.sin(rad) * weight;
      sumCos += Math.cos(rad) * weight;
      weightSum += weight;
    }

    const avgS = sumS / count;
    const avgV = sumV / count;

    // 無彩色（黒・グレー・白）は先頭グループ (0〜100) に明度順で並べる
    if (avgS < 0.14 || avgV < 0.12 || weightSum < 0.01) {
      return Number((avgV * 100).toFixed(4));
    }

    let avgHue = (Math.atan2(sumSin, sumCos) * 180) / Math.PI;
    if (avgHue < 0) avgHue += 360;

    // 24段階の色相バケット（15度刻み）＋同色相内は明度順
    const hueBucket = Math.min(23, Math.floor(avgHue / 15));
    return Number((100 + hueBucket * 10 + avgV * 9).toFixed(4));
  } catch {
    return null;
  }
}
