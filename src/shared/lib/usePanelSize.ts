import { useEffect, useRef, useState } from "react";

const COLLAPSE_DISTANCE = 40;

export function usePanelSize(
  key: string,
  initial: number,
  min: number,
  available: number,
  previousDefault?: number
) {
  const defaultKey = `${key}:default-size`;
  const [preferred, setPreferred] = useState(() => {
    try {
      const saved = Number(localStorage.getItem(key));
      if (saved === previousDefault && localStorage.getItem(defaultKey) === null) return initial;
      return Number.isFinite(saved) && saved > 0 ? saved : initial;
    } catch {
      return initial;
    }
  });
  useEffect(() => {
    if (previousDefault === undefined) return;
    try {
      if (localStorage.getItem(defaultKey) !== null) return;
      if (Number(localStorage.getItem(key)) === previousDefault)
        localStorage.setItem(key, String(initial));
      localStorage.setItem(defaultKey, String(initial));
    } catch {
      /* Storage is optional. */
    }
  }, [defaultKey, initial, key, previousDefault]);
  const [collapsed, setCollapsed] = useState(() => {
    try {
      return localStorage.getItem(`${key}:collapsed`) === "true";
    } catch {
      return false;
    }
  });
  const [dragging, setIsDragging] = useState(false);
  const [dragSize, setDragSize] = useState<number | null>(null);
  const restoreSize = useRef<number | null>(null);
  const pendingSize = useRef<number | null>(null);
  const resizeFrame = useRef(0);
  const max = Math.max(min, available);
  const clampSize = (value: number) => Math.max(min, Math.min(Math.round(value / 4) * 4, max));
  const expandedSize =
    dragging && dragSize !== null ? clampSize(dragSize) : Math.max(min, Math.min(preferred, max));
  const previewCollapsed = dragging && dragSize !== null && dragSize <= min - COLLAPSE_DISTANCE;
  const hidden = collapsed || previewCollapsed;
  const size = hidden ? 0 : expandedSize;
  const transitionDuration = dragging && (dragSize === null || dragSize > min) ? "0ms" : "220ms";
  const cancelPreviewFrame = () => {
    cancelAnimationFrame(resizeFrame.current);
    resizeFrame.current = 0;
    pendingSize.current = null;
  };
  useEffect(() => () => cancelAnimationFrame(resizeFrame.current), []);
  const setDragging = (next: boolean) => {
    setIsDragging(next);
    if (!next) {
      cancelPreviewFrame();
      setDragSize(null);
    }
  };
  const setSize = (value: number) => {
    const next = clampSize(value);
    setPreferred(next);
    try {
      localStorage.setItem(key, String(next));
    } catch {
      /* Storage is optional. */
    }
  };
  const changeCollapsed = (next: boolean) => {
    setCollapsed(next);
    try {
      localStorage.setItem(`${key}:collapsed`, String(next));
    } catch {
      /* Storage is optional. */
    }
  };
  const finishResize = (value: number, initialSize: number) => {
    if (value <= min - COLLAPSE_DISTANCE) {
      restoreSize.current = initialSize;
      try {
        localStorage.setItem(key, String(initialSize));
      } catch {
        /* Storage is optional. */
      }
      changeCollapsed(true);
    } else {
      setSize(value);
    }
    setDragging(false);
  };
  const expand = (requested = restoreSize.current) => {
    if (requested !== null) {
      setSize(requested);
      restoreSize.current = null;
    }
    changeCollapsed(false);
  };
  return {
    size,
    expandedSize,
    setSize,
    min,
    max,
    collapsed: hidden,
    dragging,
    transitionDuration,
    previewResize: (value: number) => {
      pendingSize.current = value;
      if (resizeFrame.current) return;
      resizeFrame.current = requestAnimationFrame(() => {
        resizeFrame.current = 0;
        setDragSize(pendingSize.current);
      });
    },
    setDragging,
    finishResize,
    expand: () => expand(),
    expandToMinimum: () => expand(min),
    collapse: () => {
      restoreSize.current = expandedSize;
      changeCollapsed(true);
    },
  };
}

export function useWindowSize() {
  const [size, setSize] = useState(() => ({
    width: window.innerWidth,
    height: window.innerHeight,
  }));
  useEffect(() => {
    const update = () => setSize({ width: window.innerWidth, height: window.innerHeight });
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  }, []);
  return size;
}
