import { getMeituLiveFrame, startMeituLiveCapture, stopMeituLiveCapture } from "@shared/lib/tauri";
import { useEffect, useRef } from "react";

export const useMeituLiveCapture = (active: boolean) => {
  const canvas = useRef<HTMLCanvasElement>(null);
  const ready = useRef(false);

  useEffect(() => {
    const surface = canvas.current;
    const context = surface?.getContext("2d", { alpha: false });
    if (!active || !surface || !context) return;

    const id = crypto.randomUUID();
    let disposed = false;
    let animation = 0;
    const started = startMeituLiveCapture(id);
    const draw = async () => {
      try {
        const frame = await getMeituLiveFrame(id);
        if (disposed) return;
        if (frame.byteLength >= 8) {
          const header = new DataView(frame);
          const width = header.getUint32(0, true);
          const height = header.getUint32(4, true);
          if (width && height && frame.byteLength === 8 + width * height * 4) {
            if (surface.width !== width) surface.width = width;
            if (surface.height !== height) surface.height = height;
            context.putImageData(
              new ImageData(new Uint8ClampedArray(frame, 8), width, height),
              0,
              0
            );
            surface.style.visibility = "visible";
            ready.current = true;
          }
        }
        animation = requestAnimationFrame(() => void draw());
      } catch {
        if (!disposed) {
          ready.current = false;
          surface.style.visibility = "hidden";
          void stopMeituLiveCapture(id).catch(() => undefined);
        }
      }
    };
    void started.then(
      () => {
        if (!disposed) animation = requestAnimationFrame(() => void draw());
      },
      () => undefined
    );

    return () => {
      disposed = true;
      cancelAnimationFrame(animation);
      ready.current = false;
      surface.style.visibility = "hidden";
      void started.then(() => stopMeituLiveCapture(id)).catch(() => undefined);
    };
  }, [active]);

  return { canvas, ready };
};
