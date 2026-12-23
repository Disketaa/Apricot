import type { GalleryFolder } from "@features/photo-favorites/photoFavoritesModel";

export const GALLERY_TAB_ORDER: readonly GalleryFolder[] = [
  "all",
  "unprocessed",
  "processed",
  "favorites",
];
const STORAGE_KEY = "apricot:gallery-tab-order";
const DRAG_THRESHOLD = 5;
const TAB_EDGE_TRAVEL = 10;
const TAB_EDGE_RESISTANCE = 18;

type TabStorage = Pick<Storage, "getItem" | "setItem">;

export function loadGalleryTabOrder(storage?: TabStorage): GalleryFolder[] {
  try {
    const saved: unknown = JSON.parse((storage ?? localStorage).getItem(STORAGE_KEY) ?? "null");
    if (Array.isArray(saved)) {
      const known = GALLERY_TAB_ORDER.filter((id) => saved.includes(id));
      return [
        ...new Set(
          saved.filter((id): id is GalleryFolder => known.some((knownId) => knownId === id))
        ),
        ...GALLERY_TAB_ORDER.filter((id) => !known.includes(id)),
      ];
    }
  } catch {
    // Invalid settings or disabled storage use the default.
  }
  return [...GALLERY_TAB_ORDER];
}

export function saveGalleryTabOrder(order: readonly GalleryFolder[], storage?: TabStorage) {
  try {
    (storage ?? localStorage).setItem(STORAGE_KEY, JSON.stringify(order));
  } catch {
    // The order still applies until the window closes.
  }
}

export function galleryTabDragStarted(dx: number, dy: number) {
  return Math.abs(dx) >= DRAG_THRESHOLD && Math.abs(dx) > Math.abs(dy);
}

export function galleryTabMove<T>(order: readonly T[], from: number, to: number): T[] {
  const result = [...order];
  if (from < 0 || from >= result.length || to < 0 || to >= result.length) return result;
  result.splice(to, 0, result.splice(from, 1)[0]);
  return result;
}

export function galleryTabDropOrder<T>(
  order: readonly T[],
  from: number,
  to: number,
  drop: boolean
) {
  return drop && from !== to ? galleryTabMove(order, from, to) : null;
}

export function galleryTabDropIndex(centers: readonly number[], center: number, previous: number) {
  let index = previous;
  const hysteresis = 4;
  while (
    index < centers.length - 1 &&
    center > (centers[index] + centers[index + 1]) / 2 + hysteresis
  )
    index++;
  while (index > 0 && center < (centers[index - 1] + centers[index]) / 2 - hysteresis) index--;
  return index;
}

export function galleryTabMagneticOffset(
  pointer: number,
  target: number,
  min = -Infinity,
  max = Infinity
) {
  const clamp = (value: number) => Math.min(max, Math.max(min, value));
  const position = clamp(pointer);
  const difference = clamp(target) - position;
  const magnetic = clamp(position + difference * 0.3 * Math.max(0, 1 - Math.abs(difference) / 30));
  const beyond = pointer - position;
  // Resistance increases away from the nominal edge; visual travel is strictly bounded.
  return magnetic + TAB_EDGE_TRAVEL * (beyond / (TAB_EDGE_RESISTANCE + Math.abs(beyond)));
}

// Critically damped spring, sampled for Web Animations without overshoot.
export function galleryTabSpring(from: number, to: number) {
  const response = (t: number) => 1 - (1 + 8 * t) * Math.exp(-8 * t);
  return Array.from({ length: 17 }, (_, index) => {
    const t = index / 16;
    return { transform: `translateX(${from + ((to - from) * response(t)) / response(1)}px)` };
  });
}
