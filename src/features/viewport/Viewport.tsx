import { uploadAndProcessPhoto } from "@features/meitu/uploadPhoto";
import type { ViewMode } from "@shared/types";
import { StudioButton } from "@shared/ui";
import { convertFileSrc } from "@tauri-apps/api/core";
import { FolderOpen } from "lucide-react";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const MIN_ZOOM = 0.25;
const MAX_ZOOM = 5;
const WHEEL_ZOOM_SENSITIVITY = 0.0015;

export const Viewport: React.FC = () => {
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const viewMode = useEditorStore((state) => state.viewMode);
  const setViewMode = useEditorStore((state) => state.setViewMode);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const processingPhotoId = useEditorStore((state) => state.processingPhotoId);
  const batchProgress = useEditorStore((state) => state.batchProgress);
  const progress = useEditorStore((state) => state.progress);
  const selectedPresetId = useEditorStore((state) => state.selectedPresetId);

  const dragStartRef = useRef<{ x: number; y: number; originX: number; originY: number } | null>(
    null
  );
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

  useEffect(() => {
    setView({ scale: 1, x: 0, y: 0 });
  }, [activePhotoId]);
  const isActivePhotoProcessing = isProcessing && processingPhotoId === activePhoto?.id;
  const isActivePhotoQueued =
    isProcessing &&
    Boolean(activePhoto) &&
    !activePhoto?.processedPath &&
    processingPhotoId !== activePhoto?.id;
  const isActivePhotoLocked = isActivePhotoProcessing || isActivePhotoQueued;

  useEffect(() => {
    if (!isActivePhotoProcessing) {
      etaInitializedRef.current = false;
      setSmoothPercent(0);
      setEtaLeft(0);
      return;
    }
    if (progress) {
      setSmoothPercent((prev) => Math.max(prev, progress.percent));
      if (!etaInitializedRef.current && progress.etaSeconds > 0) {
        etaInitializedRef.current = true;
        setEtaLeft(progress.etaSeconds);
      }
    }
  }, [isActivePhotoProcessing, processingPhotoId, progress]);

  useEffect(() => {
    if (!isActivePhotoProcessing) return;
    const tickPercent = setInterval(() => {
      setSmoothPercent((prev) => {
        const floor = progressRef.current?.percent ?? 5;
        const ceiling = Math.min(96, floor + 10);
        if (prev < floor) return floor;
        if (prev < ceiling) return +(prev + 0.6).toFixed(1);
        return prev;
      });
    }, 250);
    const tickEta = setInterval(() => {
      setEtaLeft((prev) => (prev > 0 ? prev - 1 : 0));
    }, 1000);
    return () => {
      clearInterval(tickPercent);
      clearInterval(tickEta);
    };
  }, [isActivePhotoProcessing, processingPhotoId]);

  const beforeSrc = activePhoto ? convertFileSrc(activePhoto.path) : "";
  const afterSrc = activePhoto?.processedPath
    ? convertFileSrc(activePhoto.processedPath)
    : beforeSrc;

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
    if (e.buttons === 0 && e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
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
    etaLeft > 0 ? `Осталось: ${etaLeft} сек` : percent >= 90 ? "почти готово" : "в процессе...";

  return (
    <main
      onContextMenu={(e) => e.preventDefault()}
      onMouseDown={handleMouseDown}
      onMouseUp={handleMouseUp}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerCancel}
      onWheel={handleWheel}
      onDoubleClick={handleDoubleClick}
      className={`relative flex flex-1 items-center justify-center overflow-hidden bg-[#111113] pt-11 pr-[280px] pb-24 pl-12 ${
        isDragging ? "cursor-move" : "cursor-default"
      }`}
    >
      {!activePhoto ? (
        <div
          className="w-[220px]"
          onMouseDown={(e) => e.stopPropagation()}
          onPointerDown={(e) => e.stopPropagation()}
        >
          <StudioButton
            icon={FolderOpen}
            label={selectedPresetId ? "Загрузить фото" : "Выберите пресет справа"}
            disabled={!selectedPresetId}
            onClick={uploadAndProcessPhoto}
          />
        </div>
      ) : (
        <div
          key={activePhoto.id}
          ref={splitContainerRef}
          style={{
            transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})`,
            transformOrigin: "center center",
          }}
          className="relative flex items-center justify-center overflow-hidden"
        >
          <div
            className={`relative flex items-center justify-center transition-[filter] duration-300 ${
              isActivePhotoLocked ? "animate-blur-breathe" : "blur-0 brightness-100"
            }`}
          >
            {viewMode === "split" && activePhoto.processedPath ? (
              <div className="relative flex items-center justify-center">
                <img
                  src={afterSrc}
                  alt="После"
                  decoding="sync"
                  draggable={false}
                  className="max-h-[calc(100vh-172px)] max-w-[calc(100vw-360px)] object-contain"
                />
                <img
                  src={beforeSrc}
                  alt="До"
                  decoding="sync"
                  draggable={false}
                  style={{ clipPath: `inset(0 ${100 - splitPercent}% 0 0)` }}
                  className="pointer-events-none absolute inset-0 h-full w-full object-contain"
                />
                <div
                  onMouseDown={(e) => e.stopPropagation()}
                  onPointerDown={(e) => {
                    e.stopPropagation();
                    setIsSplitting(true);
                  }}
                  style={{ left: `${splitPercent}%` }}
                  className="absolute inset-y-0 z-10 w-0.5 -translate-x-1/2 cursor-ew-resize bg-white/90"
                >
                  <div className="absolute top-1/2 left-1/2 flex h-7 w-7 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full border border-white/25 bg-[#1C1C1E]/90 text-[10px] font-semibold text-white backdrop-blur-md">
                    ⇄
                  </div>
                </div>
              </div>
            ) : (
              <div className="relative flex items-center justify-center">
                <img
                  src={afterSrc}
                  alt="После"
                  decoding="sync"
                  draggable={false}
                  className={`max-h-[calc(100vh-172px)] max-w-[calc(100vw-360px)] object-contain ${
                    viewMode === "before" && activePhoto.processedPath ? "opacity-0" : "opacity-100"
                  }`}
                />
                {activePhoto.processedPath && (
                  <img
                    src={beforeSrc}
                    alt="До"
                    decoding="sync"
                    draggable={false}
                    className={`pointer-events-none absolute inset-0 h-full w-full object-contain ${
                      viewMode === "before" ? "opacity-100" : "opacity-0"
                    }`}
                  />
                )}
              </div>
            )}
          </div>

          {isActivePhotoProcessing ? (
            <div className="pointer-events-none absolute inset-0 flex items-center justify-center overflow-hidden">
              <div className="animate-shimmer-pingpong absolute inset-y-0 w-[120%] bg-gradient-to-r from-transparent via-white/[0.12] to-transparent" />
              <div className="relative flex w-[320px] flex-col gap-2.5 rounded-[12px] border border-white/[0.10] bg-[#1C1C1E]/85 p-4 backdrop-blur-xl">
                <div className="flex items-center justify-between gap-3 text-[12px]">
                  <span className="truncate font-medium text-white/90">
                    {progress?.stage ?? "Обработка..."}
                  </span>
                  <span className="shrink-0 text-white/55 tabular-nums">{percent}%</span>
                </div>
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-white/10">
                  <div
                    className="h-full rounded-full bg-[#0A84FF] transition-all duration-300"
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
      )}
    </main>
  );
};
