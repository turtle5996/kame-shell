export const MIN_IMAGE_SCALE = 0.05;
export const MAX_IMAGE_SCALE = 8;
export const IMAGE_ZOOM_STEP = 1.25;

export function clampScale(scale: number): number {
  return Math.min(MAX_IMAGE_SCALE, Math.max(MIN_IMAGE_SCALE, scale));
}

export function computeFitScale(
  natural: { w: number; h: number } | null,
  stage: { w: number; h: number },
  padding = 32,
): number {
  if (!natural || natural.w <= 0 || natural.h <= 0 || stage.w <= 0 || stage.h <= 0) return 1;
  const availW = Math.max(1, stage.w - padding * 2);
  const availH = Math.max(1, stage.h - padding * 2);
  return clampScale(Math.min(availW / natural.w, availH / natural.h, 1));
}

export function zoomOffsetForFocal(
  prevScale: number,
  nextScale: number,
  prevOffset: { x: number; y: number },
  focalFromCenter?: { x: number; y: number },
): { x: number; y: number } {
  const ratio = nextScale / prevScale;
  if (!focalFromCenter) {
    return { x: prevOffset.x * ratio, y: prevOffset.y * ratio };
  }
  return {
    x: focalFromCenter.x - (focalFromCenter.x - prevOffset.x) * ratio,
    y: focalFromCenter.y - (focalFromCenter.y - prevOffset.y) * ratio,
  };
}
