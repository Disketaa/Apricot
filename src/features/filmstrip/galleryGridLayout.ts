export const GALLERY_TILE = 72;
export const GALLERY_GAP = 8;
export const GALLERY_STRIDE = GALLERY_TILE + GALLERY_GAP;

// Zero columns identifies the horizontal filmstrip rather than a vertical grid.
export function galleryColumns(width: number, height: number) {
  return height < 2 * GALLERY_TILE + GALLERY_GAP
    ? 0
    : Math.max(1, Math.floor((width + GALLERY_GAP) / GALLERY_STRIDE));
}

export function galleryLineCount(count: number, columns: number) {
  return columns ? Math.ceil(count / columns) : count;
}

export function galleryLine(index: number, columns: number) {
  return columns ? Math.floor(index / columns) : index;
}

export function galleryTilePosition(index: number, columns: number) {
  return {
    x: (columns ? index % columns : index) * GALLERY_STRIDE,
    y: columns ? galleryLine(index, columns) * GALLERY_STRIDE : 0,
  };
}

export function galleryAnchor(columns: number, offset: number, size: number, activeIndex: number) {
  const activeStart = galleryLine(activeIndex, columns) * GALLERY_STRIDE;
  if (activeIndex >= 0 && activeStart < offset + size && activeStart + GALLERY_TILE > offset)
    return { index: activeIndex, delta: activeStart - offset };
  const line = Math.max(0, Math.floor(offset / GALLERY_STRIDE));
  return { index: line * (columns || 1), delta: line * GALLERY_STRIDE - offset };
}

export function galleryAnchoredOffset(
  anchor: ReturnType<typeof galleryAnchor>,
  columns: number,
  count: number,
  size: number
) {
  const extent = Math.max(0, galleryLineCount(count, columns) * GALLERY_STRIDE - GALLERY_GAP);
  const index = Math.max(0, Math.min(count - 1, anchor.index));
  const delta = Math.min(Math.max(0, size - GALLERY_TILE), anchor.delta);
  return Math.max(0, Math.min(extent - size, galleryLine(index, columns) * GALLERY_STRIDE - delta));
}

export function galleryTilesInArea(
  count: number,
  columns: number,
  left: number,
  top: number,
  right: number,
  bottom: number
) {
  const result: number[] = [];
  if (left >= right || top >= bottom) return result;
  const firstRow = columns ? Math.max(0, Math.floor(top / GALLERY_STRIDE)) : 0;
  const lastRow = columns
    ? Math.min(galleryLineCount(count, columns) - 1, Math.floor(bottom / GALLERY_STRIDE))
    : 0;
  const firstColumn = Math.max(0, Math.floor(left / GALLERY_STRIDE));
  const lastColumn = Math.min((columns || count) - 1, Math.floor(right / GALLERY_STRIDE));
  for (let row = firstRow; row <= lastRow; row++) {
    for (let column = firstColumn; column <= lastColumn; column++) {
      const index = row * columns + column;
      const x = column * GALLERY_STRIDE;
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
  if (viewport <= 0 || extent <= viewport + 1) return null;
  const length = Math.min(1, Math.max(viewport / extent, 16 / viewport));
  const progress = Math.max(0, Math.min(1, offset / (extent - viewport)));
  return { length: length * 100, position: progress * (1 - length) * 100 };
}
