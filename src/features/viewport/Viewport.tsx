import { convertFileSrc } from "@tauri-apps/api/core";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const MIN_ZOOM = 0.25;
const MAX_ZOOM = 5;
const WHEEL_ZOOM_SENSITIVITY = 0.0015;

export const Viewport: React.FC = () => {
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const viewMode = useEditorStore((state) => state.viewMode);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const progress = useEditorStore((state) => state.progress);

  const dragStartRef = useRef<{ x: number; y: number; originX: number; originY: number } | null>(
    null
  );
  const splitContainerRef = useRef<HTMLDivElement>(null);

  const [view, setView] = useState({ scale: 1, x: 0, y: 0 });
  const [isDragging, setIsDragging] = useState(false);
  const [isPeekingAlternate, setIsPeekingAlternate] = useState(false);
  const [splitPercent, setSplitPercent] = useState(50);
  const [isSplitting, setIsSplitting] = useState(false);
  const [smoothPercent, setSmoothPercent] = useState(0);
  const [etaLeft, setEtaLeft] = useState(0);

  useEffect(() => {
    if (!isProcessing) {
      setSmoothPercent(0);
      setEtaLeft(0);
      return;
    }
    if (progress) {
      setSmoothPercent((prev) => Math.max(prev, progress.percent));
      setEtaLeft(progress.etaSeconds);
    }
  }, [isProcessing, progress]);

  useEffect(() => {
    if (!isProcessing) return;
    const tickPercent = setInterval(() => {
      setSmoothPercent((prev) => {
        const floor = progress?.percent ?? 5;
        const ceiling = Math.min(96, floor + 10);
        if (prev < floor) return floor;
        if (prev < ceiling) return +(prev + 0.6).toFixed(1);
        return prev;
      });
    }, 250);
    const tickEta = setInterval(() => {
      setEtaLeft((prev) => (prev > 1 ? prev - 1 : prev));
    }, 1000);
    return () => {
      clearInterval(tickPercent);
      clearInterval(tickEta);
    };
  }, [isProcessing, progress?.percent]);

  const activePhoto = photos.find((p) => p.id === activePhotoId) ?? null;
  const beforeSrc = activePhoto ? convertFileSrc(activePhoto.path) : "";
  const afterSrc = activePhoto?.processedPath
    ? convertFileSrc(activePhoto.processedPath)
    : beforeSrc;
  const effectiveMode = isPeekingAlternate
    ? viewMode === "before"
      ? "after"
      : "before"
    : viewMode;

  const handleMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.button === 2) {
      e.preventDefault();
      setIsPeekingAlternate(true);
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
      setIsPeekingAlternate(false);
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
    setIsPeekingAlternate(false);
    setIsSplitting(false);
    dragStartRef.current = null;
    setIsDragging(false);
  };

  const handleWheel = (e: React.WheelEvent<HTMLDivElement>) => {
    if (!activePhoto || e.deltaY === 0) return;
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
    setView({ scale: 1, x: 0, y: 0 });
  };

  const percent = Math.round(smoothPercent);
  const etaText = etaLeft > 0 ? `~${etaLeft} сек` : "почти готово";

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
      className={`relative flex flex-1 items-center justify-center overflow-hidden bg-black ${
        isDragging ? "cursor-move" : "cursor-default"
      }`}
    >
      {!activePhoto ? (
        <span className="text-[12px] text-white/35">Загрузите фото для начала работы</span>
      ) : (
        <div
          ref={splitContainerRef}
          style={{
            transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})`,
            transformOrigin: "center center",
          }}
          className={`relative flex max-h-full max-w-full items-center justify-center transition-[filter] duration-300 ${
            isProcessing ? "blur-md brightness-75" : "blur-0 brightness-100"
          }`}
        >
          {effectiveMode === "split" && activePhoto.processedPath ? (
            <div className="relative flex max-h-full max-w-full items-center justify-center">
              <img
                src={afterSrc}
                alt="После"
                decoding="sync"
                draggable={false}
                className="max-h-[calc(100vh-140px)] max-w-full object-contain"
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
            <div className="relative flex max-h-full max-w-full items-center justify-center">
              <img
                src={afterSrc}
                alt="После"
                decoding="sync"
                draggable={false}
                className={`max-h-[calc(100vh-140px)] max-w-full object-contain ${
                  effectiveMode === "before" ? "opacity-0" : "opacity-100"
                }`}
              />
              {activePhoto.processedPath && (
                <img
                  src={beforeSrc}
                  alt="До"
                  decoding="sync"
                  draggable={false}
                  className={`pointer-events-none absolute inset-0 h-full w-full object-contain ${
                    effectiveMode === "before" ? "opacity-100" : "opacity-0"
                  }`}
                />
              )}
            </div>
          )}
        </div>
      )}

      {isProcessing && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center">
          <div className="flex w-[300px] flex-col gap-2.5 rounded-[12px] border border-white/[0.10] bg-[#1C1C1E]/85 p-4 backdrop-blur-xl">
            <div className="flex items-center justify-between text-[12px]">
              <span className="font-medium text-white/90">{progress?.stage ?? "Обработка..."}</span>
              <span className="text-white/55 tabular-nums">{percent}%</span>
            </div>
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-white/10">
              <div
                className="h-full rounded-full bg-[#0A84FF] transition-all duration-300"
                style={{ width: `${Math.max(5, percent)}%` }}
              />
            </div>
            <div className="flex items-center justify-between text-[11px] text-white/50 tabular-nums">
              <span>Meitu AI</span>
              <span>Осталось: {etaText}</span>
            </div>
          </div>
        </div>
      )}

      <div className="pointer-events-none absolute bottom-4 left-1/2 flex h-8 -translate-x-1/2 items-center rounded-[10px] border border-white/[0.08] bg-[#1C1C1E]/75 px-3 text-[11px] font-medium text-white/80 backdrop-blur-xl tabular-nums">
        {Math.round(view.scale * 100)}%
      </div>
    </main>
  );
};
