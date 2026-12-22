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

export const Viewport: React.FC = () => {
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const viewMode = useEditorStore((state) => state.viewMode);
  const setViewMode = useEditorStore((state) => state.setViewMode);
  const isUpdatingPhotos = useEditorStore((state) => state.isUpdatingPhotos);
  const { isProcessing, processingPhotoIds, queuedPhotoIds, batchProgress, progress } =
    useProcessingProgress();

  const dragStartRef = useRef<{ x: number; y: number; originX: number; originY: number } | null>(
    null
  );
  const viewportRef = useRef<HTMLElement>(null);
  const splitContainerRef = useRef<HTMLDivElement>(null);
  const peekReturnModeRef = useRef<ViewMode | null>(null);

  const [view, setView] = useState({ scale: 1, x: 0, y: 0 });
  const [isDragging, setIsDragging] = useState(false);
  const [splitPercent, setSplitPercent] = useState(50);
  const [isSplitting, setIsSplitting] = useState(false);
  const [smoothPercent, setSmoothPercent] = useState(0);
  const [etaLeft, setEtaLeft] = useState(0);
  const etaInitializedRef = useRef(false);
  const progressRef = useRef(progress);
  progressRef.current = progress;

  const activePhoto = photos.find((p) => p.id === activePhotoId) ?? null;

  useLayoutEffect(() => {
    setView({ scale: 1, x: 0, y: 0 });
  }, [activePhotoId]);
  const processingPhotoId =
    isProcessing && activePhoto && processingPhotoIds.includes(activePhoto.id)
      ? activePhoto.id
      : null;
  const isActivePhotoProcessing = processingPhotoId !== null;
  const isActivePhotoQueued =
    isProcessing &&
    activePhoto !== null &&
    !isActivePhotoProcessing &&
    (queuedPhotoIds?.includes(activePhoto.id) ?? !activePhoto.processedPath);
  const isActivePhotoLocked = isActivePhotoProcessing || isActivePhotoQueued;
  const isProjectRun = queuedPhotoIds !== null;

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

  const handleMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!activePhoto || isActivePhotoLocked) return;
    if (e.button === 2) {
      e.preventDefault();
      if (peekReturnModeRef.current === null) {
        peekReturnModeRef.current = viewMode;
        setViewMode(viewMode === "before" ? "after" : "before");
      }
      return;
    }
    if ((e.button !== 0 && e.button !== 1) || isSplitting) return;
    if (e.button === 1) e.preventDefault();
    dragStartRef.current = {
      x: e.clientX,
      y: e.clientY,
      originX: view.x,
      originY: view.y,
    };
    setIsDragging(true);
  };

  const handleMouseUp = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.button === 2) {
      if (peekReturnModeRef.current !== null) {
        setViewMode(peekReturnModeRef.current);
        peekReturnModeRef.current = null;
      }
      return;
    }
    if (isSplitting) {
      setIsSplitting(false);
      return;
    }
    if (isDragging && (e.button === 0 || e.button === 1)) {
      dragStartRef.current = null;
      setIsDragging(false);
    }
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.setPointerCapture(e.pointerId);
    }
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (isSplitting && splitContainerRef.current) {
      const rect = splitContainerRef.current.getBoundingClientRect();
      if (rect.width > 0) {
        const next = ((e.clientX - rect.left) / rect.width) * 100;
        setSplitPercent(Math.max(0, Math.min(100, next)));
      }
      return;
    }

    const start = dragStartRef.current;
    if (!isDragging || !start) return;
    const nextX = start.originX + (e.clientX - start.x);
    const nextY = start.originY + (e.clientY - start.y);
    setView((prev) => ({
      ...prev,
      x: nextX,
      y: nextY,
    }));
  };

  const handlePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.buttons !== 0) return;
    if (isSplitting) setIsSplitting(false);
    if (e.currentTarget.hasPointerCapture(e.pointerId))
      e.currentTarget.releasePointerCapture(e.pointerId);
  };

  const handlePointerCancel = () => {
    if (peekReturnModeRef.current !== null) {
      setViewMode(peekReturnModeRef.current);
      peekReturnModeRef.current = null;
    }
    setIsSplitting(false);
    dragStartRef.current = null;
    setIsDragging(false);
  };

  const handleWheel = (e: React.WheelEvent<HTMLDivElement>) => {
    if (!activePhoto || isActivePhotoLocked || e.deltaY === 0) return;
    const factor = Math.exp(-e.deltaY * WHEEL_ZOOM_SENSITIVITY);
    setView((prev) => {
      const nextScale = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, prev.scale * factor));
      if (nextScale === prev.scale) return prev;
      const ratio = nextScale / prev.scale;
      return {
        scale: nextScale,
        x: prev.x * ratio,
        y: prev.y * ratio,
      };
    });
  };

  const handleDoubleClick = () => {
    if (!activePhoto || isActivePhotoLocked) return;
    setView({ scale: 1, x: 0, y: 0 });
  };

  const percent = Math.round(smoothPercent);
  const etaText =
    etaLeft > 0
      ? `Осталось: ${etaLeft} сек`
      : percent >= 90 && (!batchProgress || batchProgress.current === batchProgress.total)
        ? "почти готово"
        : "в процессе...";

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
      onWheel={handleWheel}
      onDoubleClick={handleDoubleClick}
      className={`relative flex flex-1 items-center justify-center overflow-hidden bg-[#111113] pt-11 pr-[var(--sidebar-width)] pb-[var(--gallery-height)] transition-[padding-right,padding-bottom] duration-[var(--panel-transition-duration)] motion-reduce:transition-none ${
        isDragging ? "cursor-move" : "cursor-default"
      }`}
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
            disabled={isUpdatingPhotos || isProcessing}
            onClick={uploadPhoto}
          />
        </div>
      ) : (
        <div
          ref={splitContainerRef}
          style={{
            transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})`,
            transformOrigin: "center center",
          }}
          className="relative flex items-center justify-center rounded-lg"
        >
          <div
            aria-hidden
            data-active={
              Boolean(activePhoto.processedPath) && viewMode !== "before" && !isActivePhotoLocked
            }
            className="processed-photo-glow pointer-events-none absolute inset-0 rounded-lg"
          />
          <div className="relative flex items-center justify-center overflow-hidden rounded-lg">
            <div
              className={`relative flex items-center justify-center transition-[filter] duration-300 ${
                isActivePhotoLocked ? "animate-blur-breathe" : "blur-0 brightness-100"
              }`}
            >
              <ViewportPhoto
                photo={activePhoto}
                viewMode={viewMode}
                splitPercent={splitPercent}
                onSplitStart={(event) => {
                  if (event.button !== 0 || isActivePhotoLocked) return;
                  event.stopPropagation();
                  viewportRef.current?.setPointerCapture(event.pointerId);
                  setIsSplitting(true);
                }}
              />
            </div>

            {isActivePhotoProcessing ? (
              <div className="pointer-events-none absolute inset-0 flex items-center justify-center overflow-hidden">
                <StudioLoadingGradient bandClassName="w-[120%] via-white/[0.12]" />
                <div className="relative flex w-[320px] flex-col gap-2.5 rounded-[12px] border border-white/[0.10] bg-[#1C1C1E]/85 p-4 backdrop-blur-xl">
                  <div className="flex items-center justify-between gap-3 text-[12px]">
                    <span className="truncate font-medium text-white/90">
                      {progress?.stage ?? "Обработка..."}
                    </span>
                    <span className="shrink-0 text-white/55 tabular-nums">{percent}%</span>
                  </div>
                  <div className="h-1.5 w-full overflow-hidden rounded-full bg-white/10">
                    <div
                      className="h-full rounded-full bg-[#FB9F3A] transition-all duration-300"
                      style={{ width: `${Math.max(5, percent)}%` }}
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
              </div>
            ) : isActivePhotoQueued ? (
              <div className="pointer-events-none absolute inset-0 flex items-center justify-center overflow-hidden">
                <div className="relative rounded-[12px] border border-white/[0.10] bg-[#1C1C1E]/85 px-4 py-2.5 text-[12px] font-medium text-white/85 backdrop-blur-xl tabular-nums">
                  {batchProgress
                    ? `В очереди (${batchProgress.current} из ${batchProgress.total})...`
                    : "В очереди на обработку..."}
                </div>
              </div>
            ) : null}
          </div>
        </div>
      )}
    </main>
  );
};
