import { galleryPhotos } from "@features/photo-favorites/photoFavoritesModel";
import {
  createContext,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  type RefObject,
  useContext,
  useRef,
  useState,
} from "react";

import { useEditorStore } from "@/store/useEditorStore";

interface Area {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

interface Gallery {
  footerRef: RefObject<HTMLElement | null>;
  scrollRef: RefObject<HTMLDivElement | null>;
  rowRef: RefObject<HTMLDivElement | null>;
  previewSelection: ReadonlySet<string> | null;
}

const GalleryContext = createContext<Gallery | null>(null);
export const FILMSTRIP_PHOTO_SIZE = 72;
export const FILMSTRIP_PHOTO_GAP = 12;

export function usePhotoSelectionGallery() {
  const gallery = useContext(GalleryContext);
  if (!gallery) throw new Error("Filmstrip requires PhotoSelectionSurface");
  return gallery;
}

export function PhotoSelectionSurface({
  children,
  className,
}: {
  children: ReactNode;
  className: string;
}) {
  const footerRef = useRef<HTMLElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const rowRef = useRef<HTMLDivElement>(null);
  const start = useRef<{ pointerId: number; x: number; y: number; additive: boolean } | null>(null);
  const dragged = useRef(false);
  const [area, setArea] = useState<Area | null>(null);
  const [previewSelection, setPreviewSelection] = useState<ReadonlySet<string> | null>(null);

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

  function intersectingIds(box: Area, surface: HTMLDivElement) {
    const scroll = scrollRef.current;
    const row = rowRef.current;
    if (!scroll || !row) return [];
    const bounds = surface.getBoundingClientRect();
    const gallery = scroll.getBoundingClientRect();
    const content = row.getBoundingClientRect();
    const stride = FILMSTRIP_PHOTO_SIZE + FILMSTRIP_PHOTO_GAP;
    const columns = Math.max(1, Math.floor((scroll.clientWidth + FILMSTRIP_PHOTO_GAP) / stride));
    const clipLeft = Math.max(box.left, gallery.left - bounds.left);
    const clipRight = Math.min(box.right, gallery.left + scroll.clientWidth - bounds.left);
    const clipTop = Math.max(box.top, gallery.top - bounds.top);
    const clipBottom = Math.min(box.bottom, gallery.top + scroll.clientHeight - bounds.top);
    if (clipLeft >= clipRight || clipTop >= clipBottom) return [];
    const { photos, galleryFolder } = useEditorStore.getState();
    return galleryPhotos(photos, galleryFolder).flatMap((photo, index) => {
      const left = content.left - bounds.left + (index % columns) * stride;
      const top = content.top - bounds.top + 12 + Math.floor(index / columns) * stride;
      return left < clipRight &&
        left + FILMSTRIP_PHOTO_SIZE > clipLeft &&
        top < clipBottom &&
        top + FILMSTRIP_PHOTO_SIZE > clipTop
        ? [photo.id]
        : [];
    });
  }

  function clear(event: PointerEvent<HTMLDivElement>) {
    if (start.current?.pointerId !== event.pointerId) return;
    start.current = null;
    setArea(null);
    setPreviewSelection(null);
  }

  function handlePointerDown(event: PointerEvent<HTMLDivElement>) {
    if (!event.isPrimary || event.button !== 0) return;
    dragged.current = false;
    const scroll = scrollRef.current;
    const target = event.target as Element;
    if (
      !scroll ||
      event.pointerType === "touch" ||
      target.closest('button, dialog, [data-gallery-actions], [role="separator"]')
    )
      return;
    const onFilmstrip = footerRef.current?.contains(target);
    const fromViewport = event.shiftKey && target.closest("[data-photo-viewport]");
    if (!onFilmstrip && !fromViewport) return;

    const gallery = scroll.getBoundingClientRect();
    if (scroll.contains(target) && event.clientX >= gallery.left + scroll.clientWidth) return;
    start.current = {
      pointerId: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      additive: event.ctrlKey || event.metaKey,
    };
    scroll.focus({ preventScroll: true });

    if (fromViewport) {
      // Cancel the compatibility mouse event that would begin panning.
      event.preventDefault();
      event.stopPropagation();
      event.currentTarget.setPointerCapture(event.pointerId);
    }
  }

  function handlePointerMove(event: PointerEvent<HTMLDivElement>) {
    const origin = start.current;
    if (origin?.pointerId !== event.pointerId) return;
    if (!dragged.current && Math.hypot(event.clientX - origin.x, event.clientY - origin.y) < 4)
      return;
    if (!event.currentTarget.hasPointerCapture(event.pointerId))
      event.currentTarget.setPointerCapture(event.pointerId);
    dragged.current = true;
    const box = getArea(event);
    if (!box) return;
    const existing = origin.additive ? useEditorStore.getState().selectedPhotoIds : [];
    setArea(box);
    setPreviewSelection(new Set([...existing, ...intersectingIds(box, event.currentTarget)]));
  }

  function handlePointerUp(event: PointerEvent<HTMLDivElement>) {
    if (start.current?.pointerId !== event.pointerId) return;
    const box = getArea(event);
    if (dragged.current && box) {
      useEditorStore
        .getState()
        .selectPhotoArea(intersectingIds(box, event.currentTarget), start.current.additive);
    }
    clear(event);
  }

  function handleClickCapture(event: MouseEvent<HTMLDivElement>) {
    if (event.detail > 0 && dragged.current) {
      dragged.current = false;
      event.stopPropagation();
    }
  }

  return (
    <GalleryContext.Provider value={{ footerRef, scrollRef, rowRef, previewSelection }}>
      <div
        className={className}
        onPointerDownCapture={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        onPointerCancel={clear}
        onLostPointerCapture={clear}
        onPointerLeave={(event) => {
          if (!event.currentTarget.hasPointerCapture(event.pointerId)) clear(event);
        }}
        onClickCapture={handleClickCapture}
      >
        {children}
        {area && (
          <div
            aria-hidden
            className="pointer-events-none absolute z-30 border border-[#FB9F3A] bg-[#FB9F3A]/15"
            style={{
              left: area.left,
              top: area.top,
              width: area.right - area.left,
              height: area.bottom - area.top,
            }}
          />
        )}
      </div>
    </GalleryContext.Provider>
  );
}
