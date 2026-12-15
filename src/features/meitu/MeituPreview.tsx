import { useEffect, useRef, useState } from "react";
import { captureMeituPreview } from "@shared/lib/tauri";

// Calibration for the currently tested Meitu editor; bottom toolbar is 284 pixels.
const TOOLBAR_HEIGHT = 284;

export function MeituPreview() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [error, setError] = useState("");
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
        const height = bounds.getInt32(12, true) - y - TOOLBAR_HEIGHT;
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
      if (!stopped) timer = setTimeout(update, 100);
    }
    void update();
    return () => { stopped = true; clearTimeout(timer); };
  }, []);
  return <>{error && <span className="text-white/50">{error}</span>}<canvas ref={canvas} aria-label="Предпросмотр Meitu" className="max-h-full max-w-full object-contain" /></>;
}
