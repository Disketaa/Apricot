import {
  getMeituLiveFrame,
  refreshMeituCaptureGeometry,
  startMeituLiveCapture,
  stopMeituLiveCapture,
} from "@shared/lib/tauri";
import { useEffect, useRef, useState } from "react";

let captureLifecycle: Promise<void> = Promise.resolve();
const queueLifecycle = <T>(operation: () => Promise<T>): Promise<T> => {
  const result = captureLifecycle.then(operation);
  captureLifecycle = result.then(
    () => undefined,
    () => undefined
  );
  return result;
};

// A freshly created (or resized) window surface captures as uniformly black
// until the editor paints for the first time. Such frames must never reach
// the canvas, the readiness barrier, or saved snapshots.
const hasFrameContent = (pixels: Uint8ClampedArray) => {
  const stride = Math.max(4, ((pixels.length / 4 / 256) | 0) * 4);
  for (let i = 0; i < pixels.length; i += stride) {
    if (pixels[i] > 16 || pixels[i + 1] > 16 || pixels[i + 2] > 16) return true;
  }
  return false;
};

export const useMeituLiveCapture = (
  active: boolean,
  editorReady: boolean,
  onError: (message: string) => void
) => {
  const canvas = useRef<HTMLCanvasElement>(null);
  const ready = useRef(false);
  const [available, setAvailable] = useState(false);
  const sessionId = useRef(crypto.randomUUID());
  const registration = useRef<Promise<void> | null>(null);
  const captureError = useRef<string | null>(null);
  const sequence = useRef(0);
  const editorReadyRef = useRef(editorReady);
  editorReadyRef.current = editorReady;
  const id = sessionId.current;

  const begin = () => {
    const nextId = crypto.randomUUID();
    sessionId.current = nextId;
    captureError.current = null;
    sequence.current = 0;
    ready.current = false;
    setAvailable(false);
    if (canvas.current) canvas.current.style.visibility = "hidden";
    registration.current = queueLifecycle(() => startMeituLiveCapture(nextId));
    return registration.current.then(() => nextId);
  };

  useEffect(() => {
    const surface = canvas.current;
    const context = surface?.getContext("2d", { alpha: false });
    if (!active || !surface || !context) return;

    let disposed = false;
    const isCurrent = () => !disposed && sessionId.current === id;
    let animation = 0;
    const captureStartTime = performance.now();
    const draw = async () => {
      try {
        const frame = await getMeituLiveFrame(id);
        if (!isCurrent()) return;
        if (frame.byteLength >= 16) {
          const header = new DataView(frame);
          const width = header.getUint32(0, true);
          const height = header.getUint32(4, true);
          if (width && height && frame.byteLength === 16 + width * height * 4) {
            const pixels = new Uint8ClampedArray(frame, 16);
            if (!hasFrameContent(pixels)) {
              // Skip the frame entirely: keep the last painted canvas state
              // and do not advance the sequence, so freshness checks wait
              // for the first frame with real content.
              if (isCurrent()) animation = requestAnimationFrame(() => void draw());
              return;
            }
            if (editorReadyRef.current && (width !== 374 || height !== 805)) {
              await refreshMeituCaptureGeometry(id);
              if (isCurrent()) animation = requestAnimationFrame(() => void draw());
              return;
            }
            if (surface.width !== width) surface.width = width;
            if (surface.height !== height) surface.height = height;
            context.putImageData(new ImageData(pixels, width, height), 0, 0);
            surface.style.visibility = "visible";
            if (!ready.current) {
              ready.current = true;
              setAvailable(true);
              console.info(
                "[Apricot][scenario] первый кадр захвата, мс:",
                Math.round(performance.now() - captureStartTime),
                width,
                height
              );
            }
            sequence.current = Number(header.getBigUint64(8, true));
          }
        }
        animation = requestAnimationFrame(() => void draw());
      } catch (error) {
        if (isCurrent()) {
          captureError.current = String(error);
          ready.current = false;
          setAvailable(false);
          surface.style.visibility = "hidden";
          onError(captureError.current);
        }
      }
    };
    void registration.current?.then(
      () => {
        if (isCurrent()) animation = requestAnimationFrame(() => void draw());
      },
      () => undefined
    );

    return () => {
      disposed = true;
      cancelAnimationFrame(animation);
      ready.current = false;
      setAvailable(false);
      surface.style.visibility = "hidden";
      void queueLifecycle(() => stopMeituLiveCapture(id)).catch(() => undefined);
    };
  }, [active, id, onError]);

  const snapshot = async (afterSequence: number) => {
    const deadline = performance.now() + 1500;
    await new Promise((resolve) => window.setTimeout(resolve, 100));
    while (ready.current && sequence.current <= afterSequence && performance.now() < deadline) {
      await new Promise((resolve) => window.setTimeout(resolve, 50));
    }
    const surface = canvas.current;
    if (!ready.current || !surface || sequence.current <= afterSequence) return null;
    const blob = await new Promise<Blob | null>((resolve) => surface.toBlob(resolve, "image/png"));
    if (!blob) return null;
    return {
      bytes: new Uint8Array(await blob.arrayBuffer()),
      width: surface.width,
      height: surface.height,
    };
  };

  const waitForDimensions = async (width: number, height: number) => {
    const deadline = performance.now() + 8000;
    const captureId = sessionId.current;
    let nextRefresh = 0;
    while (performance.now() < deadline) {
      if (captureError.current) throw new Error(captureError.current);
      if (ready.current && canvas.current?.width === width && canvas.current.height === height)
        return;
      if (ready.current && performance.now() >= nextRefresh) {
        await refreshMeituCaptureGeometry(captureId).catch(() => undefined);
        nextRefresh = performance.now() + 500;
      }
      await new Promise((resolve) => window.setTimeout(resolve, 25));
    }
    throw new Error("Не удалось получить кадр редактора Meitu нужного размера.");
  };

  return {
    canvas,
    begin,
    ready,
    available,
    sessionId,
    sequence,
    snapshot,
    waitForDimensions,
  };
};
