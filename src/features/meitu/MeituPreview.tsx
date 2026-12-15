import { captureMeituPreview } from "@shared/lib/tauri";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

// Calibration for the currently tested Meitu editor; bottom toolbar ratio (~14.5% of window height).
const TOOLBAR_HEIGHT_RATIO = 0.145;
const MIN_ZOOM = 0.25;
const MAX_ZOOM = 5;
const WHEEL_ZOOM_SENSITIVITY = 0.0015;

interface ViewportState {
  scale: number;
  x: number;
  y: number;
}

interface MeituPreviewProps {
  onZoomChange?: (zoomPercent: number) => void;
}

export function MeituPreview({ onZoomChange }: MeituPreviewProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const dragStartRef = useRef<{ x: number; y: number; originX: number; originY: number } | null>(
    null
  );

  const calibrationTarget = useEditorStore((state) => state.calibrationTarget);
  const setCalibrationTarget = useEditorStore((state) => state.setCalibrationTarget);
  const setRetouchCoords = useEditorStore((state) => state.setRetouchCoords);
  const addLog = useEditorStore((state) => state.addLog);

  const calibrationRef = useRef(calibrationTarget);
  calibrationRef.current = calibrationTarget;

  const [error, setError] = useState("");
  const [view, setView] = useState<ViewportState>({ scale: 1, x: 0, y: 0 });
  const [isDragging, setIsDragging] = useState(false);

  useEffect(() => {
    onZoomChange?.(Math.round(view.scale * 100));
  }, [view.scale, onZoomChange]);

  useEffect(() => {
    if (calibrationTarget) {
      setView({ scale: 1, x: 0, y: 0 });
    }
  }, [calibrationTarget]);

  useEffect(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    async function update() {
      try {
        const bytes = await captureMeituPreview();
        const bounds = new DataView(bytes, 0, 16);
        const x = bounds.getInt32(0, true);
        const y = bounds.getInt32(4, true);
        const width = bounds.getInt32(8, true) - x;
        const rawHeight = bounds.getInt32(12, true) - y;
        const height = calibrationRef.current
          ? rawHeight
          : rawHeight - Math.round(rawHeight * TOOLBAR_HEIGHT_RATIO);
        const bitmap = await createImageBitmap(new Blob([bytes.slice(16)], { type: "image/png" }));
        if (!stopped && canvas.current) {
          const target = canvas.current;
          target.width = width;
          target.height = height;
          target.getContext("2d")?.drawImage(bitmap, x, y, width, height, 0, 0, target.width, target.height);
          setError("");
        }
        bitmap.close();
      } catch {
        if (!stopped) setError("Не удалось получить изображение Meitu");
      }
      if (!stopped) timer = setTimeout(update, 250);
    }
    void update();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, []);

  const handleCanvasClick = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!calibrationTarget || !canvas.current) return;
    const rect = canvas.current.getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) return;

    const rx = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
    const ry = Math.max(0, Math.min(1, (e.clientY - rect.top) / rect.height));
    setRetouchCoords({ rx, ry });
    setCalibrationTarget(null);
    addLog(`Откалибровано «Ретушь»: (${rx.toFixed(4)}, ${ry.toFixed(4)})`);
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (calibrationTarget || e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    dragStartRef.current = {
      x: e.clientX,
      y: e.clientY,
      originX: view.x,
      originY: view.y,
    };
    setIsDragging(true);
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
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
    if (!isDragging) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    dragStartRef.current = null;
    setIsDragging(false);
  };

  const handleWheel = (e: React.WheelEvent<HTMLDivElement>) => {
    if (calibrationTarget || e.deltaY === 0) return;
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
    if (calibrationTarget) return;
    setView({ scale: 1, x: 0, y: 0 });
  };

  return (
    <div
      ref={containerRef}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerUp}
      onWheel={handleWheel}
      onDoubleClick={handleDoubleClick}
      className={`flex h-full w-full items-center justify-center overflow-hidden ${
        calibrationTarget
          ? "cursor-crosshair"
          : isDragging
            ? "cursor-pointer"
            : "cursor-default"
      }`}
    >
      {error && <span className="text-white/50">{error}</span>}
      <canvas
        ref={canvas}
        onClick={handleCanvasClick}
        aria-label="Предпросмотр Meitu"
        style={{
          transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})`,
          transformOrigin: "center center",
        }}
        className="max-h-full max-w-full object-contain"
      />
    </div>
  );
}
