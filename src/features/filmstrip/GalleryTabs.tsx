import { type GalleryFolder, galleryPhotos } from "@features/photo-favorites/photoFavoritesModel";
import { StudioTab } from "@shared/ui";
import { Folder, FolderHeart, Image, Wand2 } from "lucide-react";
import {
  type KeyboardEvent,
  memo,
  type PointerEvent,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import { useEditorStore } from "@/store/useEditorStore";

import {
  galleryTabDragStarted,
  galleryTabDropIndex,
  galleryTabDropOrder,
  galleryTabMagneticOffset,
  galleryTabMove,
  galleryTabSpring,
  loadGalleryTabOrder,
  saveGalleryTabOrder,
} from "./galleryTabOrder";

const TABS = {
  all: { label: "Фото", icon: Folder },
  unprocessed: { label: "Необработано", icon: Image },
  processed: { label: "Обработано", icon: Wand2 },
  favorites: { label: "Лучшие", icon: FolderHeart },
} satisfies Record<GalleryFolder, { label: string; icon: typeof Folder }>;

interface Drag {
  pointer: number;
  id: GalleryFolder;
  x: number;
  y: number;
  active: boolean;
  from: number;
  to: number;
  left: number[];
  width: number[];
  gap: number;
}

export const GalleryTabs = memo(function GalleryTabs() {
  const folder = useEditorStore((state) => state.galleryFolder);
  const setFolder = useEditorStore((state) => state.setGalleryFolder);
  const photos = useEditorStore((state) => state.photos);
  const [order, setOrder] = useState(loadGalleryTabOrder);
  const [dragging, setDragging] = useState<GalleryFolder | null>(null);
  const elements = useRef(new Map<GalleryFolder, HTMLDivElement>());
  const animations = useRef(new Map<GalleryFolder, Animation>());
  const drag = useRef<Drag | null>(null);
  const suppressClick = useRef(false);
  const settle = useRef<{ positions: Map<GalleryFolder, number>; focus?: HTMLElement } | null>(
    null
  );
  const counts = useMemo(
    () =>
      Object.fromEntries(
        (Object.keys(TABS) as GalleryFolder[]).map((id) => [id, galleryPhotos(photos, id).length])
      ) as Record<GalleryFolder, number>,
    [photos]
  );

  useEffect(() => {
    if (folder !== "all" && counts[folder] === 0) setFolder("all");
  }, [folder, counts, setFolder]);

  function restingLeft(element: HTMLDivElement) {
    return (element.offsetParent?.getBoundingClientRect().left ?? 0) + element.offsetLeft;
  }

  function spring(id: GalleryFolder, element: HTMLDivElement, from: number, to: number) {
    animations.current.get(id)?.cancel();
    element.style.transform = to ? `translateX(${to}px)` : "";
    if (Math.abs(to - from) < 0.5 || window.matchMedia("(prefers-reduced-motion: reduce)").matches)
      return;
    animations.current.set(id, element.animate(galleryTabSpring(from, to), { duration: 280 }));
  }

  function positions() {
    return new Map(order.map((id) => [id, elements.current.get(id)!.getBoundingClientRect().left]));
  }

  function settlePositions(before: Map<GalleryFolder, number>) {
    for (const [id, element] of elements.current) {
      spring(id, element, (before.get(id) ?? restingLeft(element)) - restingLeft(element), 0);
    }
  }

  useLayoutEffect(() => {
    const pending = settle.current;
    if (!pending) return;
    settle.current = null;
    settlePositions(pending.positions);
    pending.focus?.focus({ preventScroll: true });
  }, [order]);

  function commit(next: GalleryFolder[], before: Map<GalleryFolder, number>, focus?: HTMLElement) {
    settle.current = { positions: before, focus };
    for (const [id, element] of elements.current) {
      animations.current.get(id)?.cancel();
      element.style.transform = "";
    }
    saveGalleryTabOrder(next);
    setOrder(next);
  }

  function pointerDown(event: PointerEvent<HTMLDivElement>) {
    if (drag.current || !event.isPrimary || event.button !== 0) return;
    suppressClick.current = false;
    const target = (event.target as Element).closest("[data-gallery-tab]");
    const id = order.find((value) => elements.current.get(value) === target);
    if (!id) return;
    const tabs = order.map((value) => elements.current.get(value)!);
    drag.current = {
      pointer: event.pointerId,
      id,
      x: event.clientX,
      y: event.clientY,
      active: false,
      from: order.indexOf(id),
      to: order.indexOf(id),
      left: tabs.map((tab) => tab.offsetLeft),
      width: tabs.map((tab) => tab.getBoundingClientRect().width),
      gap: Math.max(
        0,
        tabs[1].offsetLeft - tabs[0].offsetLeft - tabs[0].getBoundingClientRect().width
      ),
    };
  }

  function pointerMove(event: PointerEvent<HTMLDivElement>) {
    const current = drag.current;
    if (!current || current.pointer !== event.pointerId) return;
    const dx = event.clientX - current.x;
    if (!current.active) {
      if (!galleryTabDragStarted(dx, event.clientY - current.y)) return;
      event.currentTarget.setPointerCapture(event.pointerId);
      current.active = true;
      suppressClick.current = true;
      setDragging(current.id);
    }
    const centers = current.left.map((left, index) => left + current.width[index] / 2);
    const to = galleryTabDropIndex(centers, centers[current.from] + dx, current.to);
    const moved = galleryTabMove(order, current.from, to);
    let nextLeft = current.left[0];
    for (const id of moved) {
      const index = order.indexOf(id);
      const element = elements.current.get(id)!;
      const offset = nextLeft - current.left[index];
      if (id === current.id) {
        animations.current.get(id)?.cancel();
        const left = current.left[current.from];
        const last = current.left.length - 1;
        const min = current.left[0] - left;
        const max = current.left[last] + current.width[last] - current.width[current.from] - left;
        const bounded = galleryTabMagneticOffset(dx, offset, min, max);
        element.style.transform = `translateX(${bounded}px)`;
      } else if (to !== current.to) {
        spring(id, element, element.getBoundingClientRect().left - restingLeft(element), offset);
      }
      nextLeft += current.width[index] + current.gap;
    }
    current.to = to;
  }

  function finish(event: PointerEvent<HTMLDivElement>, drop: boolean) {
    const current = drag.current;
    if (!current || current.pointer !== event.pointerId) return;
    drag.current = null;
    if (!current.active) return;
    const before = positions();
    setDragging(null);
    if (event.currentTarget.hasPointerCapture(event.pointerId))
      event.currentTarget.releasePointerCapture(event.pointerId);
    const next = galleryTabDropOrder(order, current.from, current.to, drop);
    if (next) commit(next, before);
    else settlePositions(before);
  }

  function keyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (drag.current || !event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const delta = event.key === "ArrowLeft" ? -1 : event.key === "ArrowRight" ? 1 : 0;
    const target = event.target as HTMLElement;
    const from = order.findIndex((id) => elements.current.get(id)?.contains(target));
    if (!delta || from < 0) return;
    event.preventDefault();
    event.stopPropagation();
    if (from + delta >= 0 && from + delta < order.length)
      commit(galleryTabMove(order, from, from + delta), positions(), target);
  }

  return (
    <div
      role="tablist"
      aria-label="Папки галереи"
      data-gallery-actions
      className="relative ml-2 flex max-w-full shrink-0 touch-pan-y items-end gap-1 self-start overflow-visible select-none"
      onPointerDown={pointerDown}
      onPointerMove={pointerMove}
      onPointerUp={(event) => finish(event, true)}
      onPointerCancel={(event) => finish(event, false)}
      onLostPointerCapture={(event) => finish(event, false)}
      onPointerLeave={(event) => {
        if (!event.currentTarget.hasPointerCapture(event.pointerId)) finish(event, false);
      }}
      onClickCapture={(event) => {
        if (event.detail > 0 && suppressClick.current) {
          event.preventDefault();
          event.stopPropagation();
          suppressClick.current = false;
        }
      }}
      onKeyDown={keyDown}
    >
      {order.map((id) => {
        const { label, icon } = TABS[id];
        const disabled = id !== "all" && counts[id] === 0;
        return (
          <div
            key={id}
            role="presentation"
            data-gallery-tab
            ref={(element) => {
              if (element) elements.current.set(id, element);
              else elements.current.delete(id);
            }}
            className={`relative flex shrink-0 ${dragging === id ? "z-10" : ""} ${disabled ? "[&>button]:pointer-events-none" : ""}`}
          >
            <StudioTab
              label={label}
              icon={icon}
              count={counts[id]}
              active={folder === id}
              disabled={disabled}
              onClick={() => setFolder(id)}
            />
          </div>
        );
      })}
    </div>
  );
});
