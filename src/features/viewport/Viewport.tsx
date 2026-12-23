import { PhotoFavoriteBackground } from "@features/photo-favorites/PhotoFavorites";
import { useProcessingProgress } from "@features/project-macros/useProcessingProgress";
import { uploadPhoto } from "@features/projects/uploadPhoto";
import type { ViewMode } from "@shared/types";
import { StudioButton, StudioLoadingGradient } from "@shared/ui";
import { Plus } from "lucide-react";
import React, { useEffect, useLayoutEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { ViewportPhoto } from "./ViewportPhoto";

const MIN_ZOOM = 0.25;
const MAX_ZOOM = 5;
const WHEEL_ZOOM_SENSITIVITY = 0.0015;

interface ViewTransform {
  scale: number;
  x: number;
  y: number;
}

const RESET_TRANSFORM: ViewTransform = { scale: 1, x: 0, y: 0 };

interface ViewportMotion {
  view: ViewTransform;
  dirty: boolean;
  frame: number | null;
  dragStart: { x: number; y: number; originX: number; originY: number } | null;
  splitting: boolean;
  splitClientX: number | null;
  splitBounds: DOMRect | null;
}

function applyTransform(element: HTMLDivElement, { scale, x, y }: ViewTransform) {
  element.style.transform = "translate3d(" + x + "px, " + y + "px, 0) scale(" + scale + ")";
}

export const Viewport = React.memo(function Viewport() {
  const activePhoto = useEditorStore(
    (state) => state.photos.find((photo) => photo.id === state.activePhotoId) ?? null
  );
  const viewMode = useEditorStore((state) => state.viewMode);
  const setViewMode = useEditorStore((state) => state.setViewMode);
  const uploadDisabled = useEditorStore((state) => state.isUpdatingPhotos || state.isProcessing);
  const isActivePhotoProcessing = useEditorStore(
    (state) =>
      state.isProcessing &&
      state.activePhotoId !== null &&
      state.processingPhotoIds.includes(state.activePhotoId)
  );
  const isActivePhotoLocked = useEditorStore((state) => {
    if (!state.isProcessing || state.activePhotoId === null) return false;
    return (
      state.processingPhotoIds.includes(state.activePhotoId) ||
      (state.queuedPhotoIds?.includes(state.activePhotoId) ??
        !state.photos.find((photo) => photo.id === state.activePhotoId)?.processedPath)
    );
  });

  const viewportRef = useRef<HTMLElement>(null);
  const transformRef = useRef<HTMLDivElement>(null);
  const peekReturnModeRef = useRef<ViewMode | null>(null);
  const motionRef = useRef<ViewportMotion>({
    view: RESET_TRANSFORM,
    dirty: false,
    frame: null,
    dragStart: null,
    splitting: false,
    splitClientX: null,
    splitBounds: null,
  });

  const activePhotoId = activePhoto?.id;
  useLayoutEffect(() => {
    const motion = motionRef.current;
    const element = transformRef.current;
    const viewport = viewportRef.current;
    if (element) applyTransform(element, RESET_TRANSFORM);
    motion.view = RESET_TRANSFORM;
    motion.dirty = false;
    motion.splitClientX = null;
    motion.splitBounds = null;
    motion.dragStart = null;
    motion.splitting = false;
    if (viewport) delete viewport.dataset.dragging;
    const observer = new ResizeObserver(() => {
      motion.splitBounds = null;
    });
    if (element) observer.observe(element);
    if (viewport) observer.observe(viewport);
    return () => {
      observer.disconnect();
      if (motion.frame !== null) cancelAnimationFrame(motion.frame);
      motion.frame = null;
    };
  }, [activePhotoId]);

  function requestMotionFrame() {
    const motion = motionRef.current;
    if (motion.frame !== null) return;
    motion.frame = requestAnimationFrame(() => {
      motion.frame = null;
      const element = transformRef.current;
      if (!element) return;
      // A comparison drag measures only when geometry changes, before DOM writes.
      if (motion.splitClientX !== null) {
        const rect = (motion.splitBounds ??= element.getBoundingClientRect());
        if (rect.width > 0) {
          const percent = ((motion.splitClientX - rect.left) / rect.width) * 100;
          element.style.setProperty("--viewport-split", Math.max(0, Math.min(100, percent)) + "%");
        }
        motion.splitClientX = null;
      }
      if (motion.dirty) {
        applyTransform(element, motion.view);
        motion.splitBounds = null;
        motion.dirty = false;
      }
    });
  }

  function updateView(view: ViewTransform) {
    motionRef.current.view = view;
    motionRef.current.dirty = true;
    requestMotionFrame();
  }

  function stopDrag() {
    const motion = motionRef.current;
    motion.dragStart = null;
    if (viewportRef.current) delete viewportRef.current.dataset.dragging;
  }

  function restorePeek() {
    const previous = peekReturnModeRef.current;
    if (previous !== null) {
      peekReturnModeRef.current = null;
      setViewMode(previous);
    }
  }

  const handleMouseDown = (e: React.MouseEvent<HTMLElement>) => {
    if (!activePhoto) return;
    if (e.button === 2) {
      e.preventDefault();
      if (peekReturnModeRef.current === null) {
        peekReturnModeRef.current = viewMode;
        setViewMode(viewMode === "before" ? "after" : "before");
      }
      return;
    }
    const motion = motionRef.current;
    if ((e.button !== 0 && e.button !== 1) || motion.splitting) return;
    if (e.button === 1) e.preventDefault();
    motion.dragStart = {
      x: e.clientX,
      y: e.clientY,
      originX: motion.view.x,
      originY: motion.view.y,
    };
    e.currentTarget.dataset.dragging = "true";
  };

  const handleMouseUp = (e: React.MouseEvent<HTMLElement>) => {
    if (e.button === 2) {
      restorePeek();
      return;
    }
    if (motionRef.current.splitting) {
      motionRef.current.splitting = false;
      return;
    }
    if (e.button === 0 || e.button === 1) stopDrag();
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLElement>) => {
    if (!e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.setPointerCapture(e.pointerId);
    }
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLElement>) => {
    const motion = motionRef.current;
    if (motion.splitting) {
      motion.splitClientX = e.clientX;
      requestMotionFrame();
      return;
    }
    const start = motion.dragStart;
    if (!start) return;
    updateView({
      scale: motion.view.scale,
      x: start.originX + e.clientX - start.x,
      y: start.originY + e.clientY - start.y,
    });
  };

  const handlePointerUp = (e: React.PointerEvent<HTMLElement>) => {
    if (e.buttons !== 0) return;
    motionRef.current.splitting = false;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  };

  const handlePointerCancel = () => {
    restorePeek();
    motionRef.current.splitting = false;
    stopDrag();
  };

  const handleSplitStart = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.stopPropagation();
    viewportRef.current?.setPointerCapture(event.pointerId);
    motionRef.current.splitting = true;
    motionRef.current.splitBounds = null;
  };

  const handleWheel = (e: React.WheelEvent<HTMLElement>) => {
    if (!activePhoto || e.deltaY === 0) return;
    const motion = motionRef.current;
    const previous = motion.view;
    const factor = Math.exp(-e.deltaY * WHEEL_ZOOM_SENSITIVITY);
    const scale = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, previous.scale * factor));
    if (scale === previous.scale) return;
    const ratio = scale / previous.scale;
    updateView({ scale, x: previous.x * ratio, y: previous.y * ratio });
  };

  const handleDoubleClick = () => {
    if (activePhoto) updateView(RESET_TRANSFORM);
  };

  return (
    <main
      ref={viewportRef}
      data-photo-viewport
      onContextMenu={(e) => e.preventDefault()}
      onMouseDown={handleMouseDown}
      onMouseUp={handleMouseUp}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerCancel}
      onLostPointerCapture={handlePointerCancel}
      onWheel={handleWheel}
      onDoubleClick={handleDoubleClick}
      className="relative flex flex-1 items-center justify-center overflow-hidden bg-[#111113] pt-11 pr-[var(--sidebar-width)] pb-[var(--gallery-height)] transition-[padding-right,padding-bottom] duration-[var(--panel-transition-duration)] motion-reduce:transition-none cursor-default data-[dragging=true]:cursor-move"
    >
      <PhotoFavoriteBackground liked={Boolean(activePhoto?.liked)} />
      {!activePhoto ? (
        <div
          className="w-[220px]"
          onMouseDown={(e) => e.stopPropagation()}
          onPointerDown={(e) => e.stopPropagation()}
        >
          <StudioButton
            icon={Plus}
            label="Добавить фото"
            disabled={uploadDisabled}
            onClick={uploadPhoto}
          />
        </div>
      ) : (
        <div ref={transformRef} className="relative flex items-center justify-center rounded-lg">
          <div
            aria-hidden
            data-active={
              Boolean(activePhoto.processedPath) && viewMode !== "before" && !isActivePhotoLocked
            }
            className="processed-photo-glow pointer-events-none absolute inset-0 rounded-lg"
          />
          <div className="relative flex items-center justify-center overflow-hidden rounded-lg">
            <div
              className={
                "relative flex items-center justify-center" +
                (isActivePhotoLocked ? " blur-[12px] brightness-[0.8]" : "")
              }
            >
              <ViewportPhoto
                photo={activePhoto}
                targetLocked={isActivePhotoLocked}
                viewMode={viewMode}
                onSplitStart={handleSplitStart}
              />
            </div>

            {isActivePhotoProcessing && (
              <div className="pointer-events-none absolute inset-0 overflow-hidden">
                <StudioLoadingGradient bandClassName="w-[120%] via-white/[0.12]" />
              </div>
            )}
          </div>
        </div>
      )}
      {activePhotoId && isActivePhotoLocked && (
        <ViewportProcessingOverlay
          activePhotoId={activePhotoId}
          isActivePhotoProcessing={isActivePhotoProcessing}
        />
      )}
    </main>
  );
});

function ViewportProcessingOverlay({
  activePhotoId,
  isActivePhotoProcessing,
}: {
  activePhotoId: string;
  isActivePhotoProcessing: boolean;
}) {
  const { queuedPhotoIds, batchProgress, progress } = useProcessingProgress();
  const processingPhotoId = isActivePhotoProcessing ? activePhotoId : null;
  const isProjectRun = queuedPhotoIds !== null;
  const [smoothPercent, setSmoothPercent] = useState(0);
  const [etaLeft, setEtaLeft] = useState(0);
  const etaInitializedRef = useRef(false);
  const progressRef = useRef(progress);
  progressRef.current = progress;

  useLayoutEffect(() => {
    etaInitializedRef.current = false;
    setSmoothPercent(0);
    setEtaLeft(0);
  }, [processingPhotoId, isActivePhotoProcessing]);

  useEffect(() => {
    if (!isActivePhotoProcessing) return;
    if (progress) {
      setSmoothPercent((prev) => Math.max(prev, progress.percent));
      if (
        !isProjectRun &&
        (progress.determinate || (!etaInitializedRef.current && progress.etaSeconds > 0))
      ) {
        etaInitializedRef.current = true;
        setEtaLeft(progress.etaSeconds);
      }
    }
  }, [isActivePhotoProcessing, isProjectRun, processingPhotoId, progress]);

  useEffect(() => {
    if (!isActivePhotoProcessing) return;
    const tickPercent = setInterval(() => {
      setSmoothPercent((prev) => {
        const floor = progressRef.current?.percent ?? 5;
        if (isProjectRun || progressRef.current?.determinate) return Math.max(prev, floor);
        const ceiling = Math.min(96, floor + 10);
        if (prev < floor) return floor;
        if (prev < ceiling) return +(prev + 0.6).toFixed(1);
        return prev;
      });
    }, 250);
    const updateEta = () => {
      if (isProjectRun && batchProgress?.estimatedEndAt !== undefined) {
        setEtaLeft(Math.max(0, Math.ceil((batchProgress.estimatedEndAt - Date.now()) / 1000)));
      } else {
        setEtaLeft((prev) => (prev > 0 ? prev - 1 : 0));
      }
    };
    if (isProjectRun) updateEta();
    const tickEta = setInterval(updateEta, 1000);
    return () => {
      clearInterval(tickPercent);
      clearInterval(tickEta);
    };
  }, [batchProgress?.estimatedEndAt, isActivePhotoProcessing, isProjectRun, processingPhotoId]);

  const percent = Math.round(smoothPercent);
  const etaText =
    etaLeft > 0
      ? `Осталось: ${etaLeft} сек`
      : percent >= 90 && (!batchProgress || batchProgress.current === batchProgress.total)
        ? "почти готово"
        : "в процессе...";

  return (
    <div className="pointer-events-none absolute top-11 right-[var(--sidebar-width)] bottom-[var(--gallery-height)] left-0 flex items-center justify-center overflow-hidden">
      {isActivePhotoProcessing ? (
        <div className="relative flex w-[320px] flex-col gap-2.5 rounded-[12px] border border-white/[0.10] bg-[#1C1C1E]/95 p-4">
          <div className="flex items-center justify-between gap-3 text-[12px]">
            <span className="truncate font-medium text-white/90">
              {progress?.stage ?? "Обработка..."}
            </span>
            <span className="shrink-0 text-white/55 tabular-nums">{percent}%</span>
          </div>
          <div className="h-1.5 w-full overflow-hidden rounded-full bg-white/10">
            <div
              className="h-full origin-left rounded-full bg-[#FB9F3A] transition-transform duration-300"
              style={{ transform: "scaleX(" + Math.max(5, percent) / 100 + ")" }}
            />
          </div>
          <div className="flex items-center justify-between text-[11px] text-white/50 tabular-nums">
            <span>
              {batchProgress
                ? `Обработка ${batchProgress.current} из ${batchProgress.total}`
                : "Обработка фото"}
            </span>
            <span>{etaText}</span>
          </div>
        </div>
      ) : (
        <div className="relative rounded-[12px] border border-white/[0.10] bg-[#1C1C1E]/95 px-4 py-2.5 text-[12px] font-medium text-white/85 tabular-nums">
          {batchProgress
            ? `В очереди (${batchProgress.current} из ${batchProgress.total})...`
            : "В очереди на обработку..."}
        </div>
      )}
    </div>
  );
}
