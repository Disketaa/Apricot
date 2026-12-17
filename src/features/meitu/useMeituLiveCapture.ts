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

export const useMeituLiveCapture = (active: boolean, editorReady: boolean) => {
  const canvas = useRef<HTMLCanvasElement>(null);
  const ready = useRef(false);
  const [available, setAvailable] = useState(false);
  const sessionId = useRef(crypto.randomUUID());
  const sequence = useRef(0);
  const editorReadyRef = useRef(editorReady);
  editorReadyRef.current = editorReady;

  useEffect(() => {
    const surface = canvas.current;
    const context = surface?.getContext("2d", { alpha: false });
    if (!active || !surface || !context) return;

    const id = sessionId.current;
    let disposed = false;
    let animation = 0;
    const captureStartTime = performance.now();
    let retryTimer = 0;
    const draw = async () => {
      try {
        const frame = await getMeituLiveFrame(id);
        if (disposed) return;
        if (frame.byteLength >= 16) {
          const header = new DataView(frame);
          const width = header.getUint32(0, true);
          const height = header.getUint32(4, true);
          if (width && height && frame.byteLength === 16 + width * height * 4) {
            if (editorReadyRef.current && (width !== 374 || height !== 805)) {
              await refreshMeituCaptureGeometry(id);
              if (!disposed) animation = requestAnimationFrame(() => void draw());
              return;
            }
            if (surface.width !== width) surface.width = width;
            if (surface.height !== height) surface.height = height;
            context.putImageData(
              new ImageData(new Uint8ClampedArray(frame, 16), width, height),
              0,
              0
            );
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
      } catch {
        if (!disposed) {
          ready.current = false;
          setAvailable(false);
          void queueLifecycle(() => stopMeituLiveCapture(id))
            .catch(() => undefined)
            .finally(() => {
              if (!disposed) retryTimer = window.setTimeout(start, 500);
            });
        }
      }
    };
    const start = () => {
      void queueLifecycle(async () => {
        if (disposed) return false;
        await startMeituLiveCapture(id);
        return true;
      }).then(
        (started) => {
          if (started && !disposed) animation = requestAnimationFrame(() => void draw());
        },
        () => {
          if (!disposed) retryTimer = window.setTimeout(start, 500);
        }
      );
    };
    start();

    return () => {
      disposed = true;
      window.clearTimeout(retryTimer);
      cancelAnimationFrame(animation);
      ready.current = false;
      setAvailable(false);
      surface.style.visibility = "hidden";
      void queueLifecycle(() => stopMeituLiveCapture(id)).catch(() => undefined);
    };
  }, [active]);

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
    const id = sessionId.current;
    let nextRefresh = 0;
    while (performance.now() < deadline) {
      if (ready.current && canvas.current?.width === width && canvas.current.height === height)
        return;
      if (ready.current && performance.now() >= nextRefresh) {
        await refreshMeituCaptureGeometry(id).catch(() => undefined);
        nextRefresh = performance.now() + 500;
      }
      await new Promise((resolve) => window.setTimeout(resolve, 25));
    }
    throw new Error("Не удалось получить кадр редактора Meitu нужного размера.");
  };

  // Guarantees the drawn frame was produced after `minSequence`, i.e. after
  // the editor finished opening — stale frames from the opening state are
  // never accepted as the playback baseline.
  const waitForFreshFrame = async (minSequence: number, width: number, height: number) => {
    const deadline = performance.now() + 8000;
    while (performance.now() < deadline) {
      if (
        ready.current &&
        canvas.current?.width === width &&
        canvas.current.height === height &&
        sequence.current > minSequence
      )
        return;
      await new Promise((resolve) => window.setTimeout(resolve, 25));
    }
    throw new Error("Не удалось получить свежий кадр редактора Meitu после открытия.");
  };

  return { canvas, ready, available, sessionId, sequence, snapshot, waitForDimensions, waitForFreshFrame };
};
