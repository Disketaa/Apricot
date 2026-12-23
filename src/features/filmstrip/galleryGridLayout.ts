export const GALLERY_TILE = 72;
export const GALLERY_GAP = 8;
export const GALLERY_STRIDE = GALLERY_TILE + GALLERY_GAP;

// Choose whole tiles near the usual 8px spacing without squeezing a gap below 4px.
function fittingColumns(width: number) {
  const minimumGap = GALLERY_GAP / 2;
  const preferred = Math.round((width + GALLERY_GAP) / GALLERY_STRIDE);
  const maximum = Math.floor((width + minimumGap) / (GALLERY_TILE + minimumGap));
  return Math.max(1, Math.min(preferred, maximum));
}

// Zero columns identifies the horizontal filmstrip rather than a vertical grid.
export function galleryColumns(width: number, height: number) {
  return height < 2 * GALLERY_TILE + GALLERY_GAP ? 0 : fittingColumns(width);
}

// The indicator takes a real 4px lane, one tile gap from the photos, only on overflow.
const GALLERY_RAIL = 4;
export function galleryGeometry(width: number, height: number, count: number) {
  let columns = galleryColumns(width, height);
  const extent = columns ? Math.ceil(count / columns) * GALLERY_STRIDE - GALLERY_GAP : 0;
  const available = width - (extent > height ? GALLERY_GAP + GALLERY_RAIL : 0);
  columns = galleryColumns(available, height);
  const slots = columns || fittingColumns(available);
  const columnStep =
    count >= slots && slots > 1 ? (available - GALLERY_TILE) / (slots - 1) : GALLERY_STRIDE;
  return { columns, columnStep };
}

export function galleryLineCount(count: number, columns: number) {
  return columns ? Math.ceil(count / columns) : count;
}

export function galleryLine(index: number, columns: number) {
  return columns ? Math.floor(index / columns) : index;
}

export function galleryTilePosition(index: number, columns: number, columnStep = GALLERY_STRIDE) {
  return {
    x: (columns ? index % columns : index) * columnStep,
    y: columns ? galleryLine(index, columns) * GALLERY_STRIDE : 0,
  };
}

export function galleryAnchor(
  columns: number,
  offset: number,
  size: number,
  activeIndex: number,
  step = GALLERY_STRIDE
) {
  const activeStart = galleryLine(activeIndex, columns) * step;
  if (activeIndex >= 0 && activeStart < offset + size && activeStart + GALLERY_TILE > offset)
    return { index: activeIndex, delta: activeStart - offset };
  const line = Math.max(0, Math.floor(offset / step));
  return { index: line * (columns || 1), delta: line * step - offset };
}

export function galleryAnchoredOffset(
  anchor: ReturnType<typeof galleryAnchor>,
  columns: number,
  count: number,
  size: number,
  step = GALLERY_STRIDE
) {
  const extent = Math.max(0, (galleryLineCount(count, columns) - 1) * step + GALLERY_TILE);
  const index = Math.max(0, Math.min(count - 1, anchor.index));
  const delta = Math.min(Math.max(0, size - GALLERY_TILE), anchor.delta);
  return Math.max(0, Math.min(extent - size, galleryLine(index, columns) * step - delta));
}

export function galleryTilesInArea(
  count: number,
  columns: number,
  left: number,
  top: number,
  right: number,
  bottom: number,
  columnStep = GALLERY_STRIDE
) {
  const result: number[] = [];
  if (left >= right || top >= bottom) return result;
  const firstRow = columns ? Math.max(0, Math.floor(top / GALLERY_STRIDE)) : 0;
  const lastRow = columns
    ? Math.min(galleryLineCount(count, columns) - 1, Math.floor(bottom / GALLERY_STRIDE))
    : 0;
  const firstColumn = Math.max(0, Math.floor(left / columnStep));
  const lastColumn = Math.min((columns || count) - 1, Math.floor(right / columnStep));
  for (let row = firstRow; row <= lastRow; row++) {
    for (let column = firstColumn; column <= lastColumn; column++) {
      const index = row * columns + column;
      const x = column * columnStep;
      const y = row * GALLERY_STRIDE;
      if (
        index < count &&
        x < right &&
        x + GALLERY_TILE > left &&
        y < bottom &&
        y + GALLERY_TILE > top
      )
        result.push(index);
    }
  }
  return result;
}

export function galleryScrollThumb(offset: number, viewport: number, extent: number) {
  if (viewport <= 0 || extent <= viewport + 0.01) return null;
  const length = Math.min(1, Math.max(viewport / extent, 16 / viewport));
  const progress = Math.max(0, Math.min(1, offset / (extent - viewport)));
  return { length: length * 100, position: progress * (1 - length) * 100 };
}
