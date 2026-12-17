import { type MouseEvent, type PointerEvent, type RefObject, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

interface Area {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export function usePhotoAreaSelection(
  scrollRef: RefObject<HTMLDivElement | null>,
  photoSize: number,
  photoStride: number
) {
  const start = useRef<{ pointerId: number; x: number; y: number; additive: boolean } | null>(null);
  const dragged = useRef(false);
  const [area, setArea] = useState<Area | null>(null);
  const photos = useEditorStore((state) => state.photos);
  const selectedPhotoIds = useEditorStore((state) => state.selectedPhotoIds);
  const selectPhotoArea = useEditorStore((state) => state.selectPhotoArea);

  function getArea(event: PointerEvent<HTMLDivElement>): Area | null {
    if (start.current?.pointerId !== event.pointerId) return null;
    const { x, y } = start.current;
    const bounds = event.currentTarget.getBoundingClientRect();
    const clampX = (value: number) => Math.max(0, Math.min(bounds.width, value - bounds.left));
    const clampY = (value: number) => Math.max(0, Math.min(bounds.height, value - bounds.top));
    return {
      left: clampX(Math.min(x, event.clientX)),
      top: clampY(Math.min(y, event.clientY)),
      right: clampX(Math.max(x, event.clientX)),
      bottom: clampY(Math.max(y, event.clientY)),
    };
  }

  function intersectingIds(box: Area) {
    const scroll = scrollRef.current;
    if (!scroll || box.top >= scroll.clientHeight || box.bottom <= 0) return [];
    const left = box.left + scroll.scrollLeft;
    const right = Math.min(box.right, scroll.clientWidth) + scroll.scrollLeft;
    return photos
      .filter((_, index) => {
        const offset = index * photoStride;
        return offset < right && offset + photoSize > left;
      })
      .map((photo) => photo.id);
  }

  function clear() {
    start.current = null;
    setArea(null);
  }

  const selected = new Set(
    area
      ? [...(start.current?.additive ? selectedPhotoIds : []), ...intersectingIds(area)]
      : selectedPhotoIds
  );

  return {
    area,
    selected,
    handlers: {
      onClickCapture(event: MouseEvent<HTMLDivElement>) {
        if (event.detail > 0 && dragged.current) {
          dragged.current = false;
          event.stopPropagation();
        }
      },
      onPointerDown(event: PointerEvent<HTMLDivElement>) {
        if (!event.isPrimary || event.button !== 0) return;
        dragged.current = false;
        start.current = null;
        if (event.pointerType === "touch" || (event.target as Element).closest("button")) return;
        const bounds = event.currentTarget.getBoundingClientRect();
        const scroll = scrollRef.current;
        if (!scroll || event.clientY - bounds.top >= scroll.clientHeight) return;
        event.currentTarget.focus({ preventScroll: true });
        start.current = {
          pointerId: event.pointerId,
          x: event.clientX,
          y: event.clientY,
          additive: event.ctrlKey || event.metaKey,
        };
      },
      onPointerMove(event: PointerEvent<HTMLDivElement>) {
        const origin = start.current;
        if (!origin || origin.pointerId !== event.pointerId) return;
        if (!dragged.current && Math.hypot(event.clientX - origin.x, event.clientY - origin.y) < 4)
          return;
        if (!dragged.current) event.currentTarget.setPointerCapture(event.pointerId);
        dragged.current = true;
        setArea(getArea(event));
      },
      onPointerUp(event: PointerEvent<HTMLDivElement>) {
        if (start.current?.pointerId !== event.pointerId) return;
        const box = getArea(event);
        if (dragged.current && box) selectPhotoArea(intersectingIds(box), start.current.additive);
        clear();
      },
      onPointerLeave(event: PointerEvent<HTMLDivElement>) {
        if (!event.currentTarget.hasPointerCapture(event.pointerId)) clear();
      },
      onPointerCancel: clear,
      onLostPointerCapture: clear,
    },
  };
}
