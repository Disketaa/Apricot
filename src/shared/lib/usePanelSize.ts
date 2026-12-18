import { useEffect, useState } from "react";

export function usePanelSize(key: string, initial: number, min: number, available: number) {
  const [preferred, setPreferred] = useState(() => {
    try {
      const saved = Number(localStorage.getItem(key));
      return Number.isFinite(saved) && saved > 0 ? saved : initial;
    } catch {
      return initial;
    }
  });
  const max = Math.max(min, available);
  const size = Math.max(min, Math.min(preferred, max));
  const setSize = (value: number) => {
    const next = Math.max(min, Math.min(Math.round(value / 4) * 4, max));
    setPreferred(next);
    try {
      localStorage.setItem(key, String(next));
    } catch {
      /* Storage is optional. */
    }
  };
  return { size, setSize, min, max };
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
