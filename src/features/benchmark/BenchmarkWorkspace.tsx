import { resolveBenchmarkInputs } from "@features/benchmark/benchmarkInputs";
import {
  type BenchmarkRunResult,
  type BenchmarkWorkerState,
  runBenchmark,
} from "@features/benchmark/runBenchmark";
import { MACRO_ICONS, resolveMacroAppearance } from "@features/macro-appearance/macroAppearance";
import { loadMacros } from "@features/meitu/macroModel";
import { Area } from "@features/meitu/WaitEditor";
import {
  type BenchmarkTelemetry,
  getBenchmarkPreviewFrame,
  getMacroReferencePhoto,
  MAX_MEITU_WORKERS,
  pickPhotos,
  sampleBenchmarkTelemetry,
} from "@shared/lib/tauri";
import { studioAccentStyle } from "@shared/tokens/studioAccent";
import {
  StudioButton,
  StudioIconButton,
  StudioSection,
  StudioSlider,
  StudioToggle,
} from "@shared/ui";
import { StudioInputAnimation } from "@shared/ui/StudioImageSurface";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Play, Plus, Smartphone, Square, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const WORKERS_STORAGE_KEY = "apricot.benchmarkWorkers";
// Actual Android frame aspect ratio of the Meitu worker display.
const FRAME_ASPECT = "aspect-[374/806]";

const loadWorkerCount = (): number => {
  try {
    const stored = Number(localStorage.getItem(WORKERS_STORAGE_KEY));
    return Number.isInteger(stored) && stored >= 1 && stored <= MAX_MEITU_WORKERS ? stored : 1;
  } catch {
    return 1;
  }
};

const saveWorkerCount = (value: number): void => {
  try {
    localStorage.setItem(WORKERS_STORAGE_KEY, String(value));
  } catch {
    // Storage unavailable — the value stays in memory only.
  }
};

const referenceFileName = (path: string): string => {
  const normalized = path.split("\\").join("/");
  return normalized.slice(normalized.lastIndexOf("/") + 1) || normalized;
};

const formatSummary = (result: BenchmarkRunResult): string => {
  const parts = [`Завершено фото: ${result.completed} из ${result.photos}`];
  if (result.cancelled) parts.push("замер отменён");
  if (result.failures.length) parts.push(`ошибок: ${result.failures.length}`);
  if (result.resultPaths[0])
    parts.push(`результаты: ${referenceFileName(result.resultPaths[0])} и другие в папке запуска`);
  return parts.join(" · ");
};

// One compact line for live sampling and the retained final summary. When the
// WSA VM process was never observed, say so instead of showing a misleading
// memory total.
const formatTelemetry = (telemetry: BenchmarkTelemetry): string =>
  `CPU система ${telemetry.totalCpuAvg.toFixed(0)}% (пик ${telemetry.totalCpuPeak.toFixed(0)}%) · ` +
  `WSA ${telemetry.wsaCpuAvg.toFixed(0)}% (пик ${telemetry.wsaCpuPeak.toFixed(0)}%) · ` +
  `Apricot ${telemetry.apricotCpuAvg.toFixed(0)}% (пик ${telemetry.apricotCpuPeak.toFixed(0)}%) · ` +
  (telemetry.wsaVmDetected
    ? `ОЗУ WSA ${telemetry.wsaMemoryAvgMb.toFixed(0)} МБ ` +
      `(пик ${telemetry.wsaMemoryPeakMb.toFixed(0)} МБ, ВМ пик ` +
      `${(telemetry.wsaVmMemoryPeakMb ?? 0).toFixed(0)} МБ)`
    : `ОЗУ WSA ${telemetry.wsaMemoryAvgMb.toFixed(0)} МБ (пик ` +
      `${telemetry.wsaMemoryPeakMb.toFixed(0)} МБ; память ВМ не учтена)`) +
  ` · ${telemetry.elapsedSeconds.toFixed(0)} с · ${telemetry.completedExports} фото · ` +
  `${telemetry.photosPerMinute.toFixed(1)} фото/мин`;

export function BenchmarkWorkspace() {
  const processing = useEditorStore((state) => state.isProcessing);
  const [scenarios] = useState(loadMacros);
  const [scenarioId, setScenarioId] = useState<string | null>(null);
  const [referencePath, setReferencePath] = useState<string | null>(null);
  const [extraSourcePaths, setExtraSourcePaths] = useState<string[]>([]);
  const [referenceError, setReferenceError] = useState("");
  const [workerCount, setWorkerCount] = useState(loadWorkerCount);
  const [photoCount, setPhotoCount] = useState(1);
  const [running, setRunning] = useState(false);
  const [activeWorkers, setActiveWorkers] = useState(0);
  const [workerStates, setWorkerStates] = useState<BenchmarkWorkerState[]>([]);
  const [summary, setSummary] = useState("");
  const [report, setReport] = useState("");
  const [copyStatus, setCopyStatus] = useState("");
  const [monitoring, setMonitoring] = useState(true);
  const [telemetry, setTelemetry] = useState<BenchmarkTelemetry | null>(null);
  const [runKey, setRunKey] = useState(0);
  const [enlargedWorker, setEnlargedWorker] = useState<number | null>(null);
  const abortRef = useRef<AbortController | null>(null);
  // Tile canvases by worker index: the lightbox mirrors the tile's canvas so
  // each worker keeps exactly one outstanding preview request.
  const previewCanvases = useRef(new Map<number, HTMLCanvasElement>());

  const start = () => {
    const scenario = scenarios.find((item) => item.id === scenarioId);
    if (!scenario || !referencePath || abortRef.current) return;
    const inputPaths = resolveBenchmarkInputs(referencePath, extraSourcePaths);
    const controller = new AbortController();
    abortRef.current = controller;
    setRunning(true);
    setSummary("");
    setReport("");
    setCopyStatus("");
    setTelemetry(null);
    setActiveWorkers(0);
    setWorkerStates([]);
    setEnlargedWorker(null);
    setRunKey((key) => key + 1);
    void runBenchmark(
      scenario,
      inputPaths,
      workerCount,
      photoCount,
      controller.signal,
      setActiveWorkers,
      setWorkerStates,
      monitoring,
      setTelemetry,
      setReport
    )
      .then((result) => setSummary(formatSummary(result)))
      .catch((error: unknown) =>
        setSummary(`Ошибка замера: ${error instanceof Error ? error.message : String(error)}`)
      )
      .finally(() => {
        abortRef.current = null;
        setRunning(false);
        setActiveWorkers(0);
      });
  };

  const cancel = () => {
    abortRef.current?.abort();
  };

  // Extra distinct source images for multi-input benchmark runs. Duplicates
  // and the bundled reference are dropped; single-reference mode is untouched
  // when nothing is added.
  const addExtraPhotos = () => {
    if (!referencePath) return;
    void pickPhotos().then(
      (photos) =>
        setExtraSourcePaths((current) =>
          resolveBenchmarkInputs(referencePath, [
            ...current,
            ...photos.map((photo) => photo.path),
          ]).slice(1)
        ),
      () => setReferenceError("Не удалось выбрать фото.")
    );
  };

  const copyReport = () => {
    void navigator.clipboard.writeText(report).then(
      () => {
        setCopyStatus("Скопировано");
        window.setTimeout(() => setCopyStatus(""), 2000);
      },
      () => setCopyStatus("Не удалось скопировать")
    );
  };

  useEffect(() => {
    saveWorkerCount(workerCount);
  }, [workerCount]);

  useEffect(() => {
    let active = true;
    getMacroReferencePhoto()
      .then((path) => {
        if (active) setReferencePath(path);
      })
      .catch((e: unknown) => {
        if (active) setReferenceError(String(e));
      });
    return () => {
      active = false;
    };
  }, []);

  // Live telemetry: one poll per second against the shared backend sampler.
  // The final summary arrives from runBenchmark's stop call and stays after
  // the run completes.
  useEffect(() => {
    if (!running) return;
    let disposed = false;
    const tick = async () => {
      try {
        const sample = await sampleBenchmarkTelemetry();
        if (!disposed) setTelemetry(sample);
      } catch {
        // The sampler is not active yet: try again on the next tick.
      }
    };
    void tick();
    const timer = window.setInterval(tick, 1000);
    return () => {
      disposed = true;
      window.clearInterval(timer);
    };
  }, [running]);

  useEffect(() => {
    if (scenarioId && !scenarios.some((scenario) => scenario.id === scenarioId))
      setScenarioId(null);
  }, [scenarios, scenarioId]);

  const canStart = Boolean(scenarioId && referencePath) && !processing && !running;
  const controlsDisabled = processing || running;
  const referenceSrc = referencePath ? convertFileSrc(referencePath) : null;

  return (
    <div className="flex w-full flex-col gap-6">
      <header className="flex flex-col gap-1">
        <span className="text-xs font-medium tracking-wide text-white/40">APRICOT / БЕНЧМАРК</span>
        <h1 className="text-2xl font-semibold text-white">Замер сценария</h1>
        <p className="text-sm text-white/60">
          Выберите сценарий и запустите замер на эталонном фото с несколькими профилями Meitu.
        </p>
      </header>

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
        <StudioSection title="Сценарий" defaultOpen>
          {scenarios.length === 0 ? (
            <p className="px-1 py-2 text-xs text-white/50">
              Сохранённых сценариев нет. Создайте сценарий во вкладке «Сценарии».
            </p>
          ) : (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(72px,1fr))] gap-2">
              {scenarios.map((scenario) => {
                const appearance = resolveMacroAppearance(scenario.appearance);
                const selected = scenario.id === scenarioId;
                return (
                  <div
                    key={scenario.id}
                    className="relative min-w-0 max-w-28"
                    style={studioAccentStyle(appearance.color)}
                  >
                    <StudioButton
                      label={scenario.name}
                      pressed={selected}
                      active={selected}
                      muted={!selected}
                      icon={MACRO_ICONS[appearance.icon].icon}
                      accent={appearance.color}
                      variant="secondary"
                      tile
                      disabled={controlsDisabled}
                      onClick={() => setScenarioId(selected ? null : scenario.id)}
                    />
                  </div>
                );
              })}
            </div>
          )}
        </StudioSection>

        <div className="flex flex-col gap-6">
          <StudioSection title="Эталонное фото" defaultOpen>
            {referenceError ? (
              <p className="px-1 py-2 text-xs text-red-400" role="alert">
                {referenceError}
              </p>
            ) : referenceSrc ? (
              <div className="flex items-center gap-3">
                <img
                  src={referenceSrc}
                  alt=""
                  draggable={false}
                  className="h-16 w-12 shrink-0 rounded-[8px] object-cover ring-1 ring-inset ring-white/[0.08]"
                />
                <span
                  className="min-w-0 truncate text-xs text-white/80"
                  title={referencePath ?? ""}
                >
                  {referencePath ? referenceFileName(referencePath) : ""}
                </span>
              </div>
            ) : (
              <p className="px-1 py-2 text-xs text-white/50">Загрузка эталонного фото…</p>
            )}
            {referencePath ? (
              <div className="mt-2 flex flex-col gap-1">
                <StudioButton
                  label="Добавить фото"
                  icon={Plus}
                  variant="secondary"
                  disabled={controlsDisabled}
                  onClick={addExtraPhotos}
                />
                {extraSourcePaths.map((path) => (
                  <div key={path} className="flex items-center gap-1">
                    <span className="min-w-0 flex-1 truncate text-xs text-white/60" title={path}>
                      {referenceFileName(path)}
                    </span>
                    <StudioIconButton
                      icon={X}
                      label="Убрать"
                      variant="ghost"
                      disabled={controlsDisabled}
                      onClick={() =>
                        setExtraSourcePaths((current) => current.filter((item) => item !== path))
                      }
                    />
                  </div>
                ))}
                {extraSourcePaths.length ? (
                  <span className="text-[11px] text-white/50 tabular-nums">
                    Разных входов: {extraSourcePaths.length + 1} · фото по очереди
                  </span>
                ) : null}
              </div>
            ) : null}
          </StudioSection>

          <StudioSection title="Запуск" defaultOpen>
            <StudioSlider
              label="Воркеры"
              value={workerCount}
              min={1}
              max={MAX_MEITU_WORKERS}
              defaultValue={1}
              disabled={controlsDisabled}
              onChange={setWorkerCount}
            />
            <StudioSlider
              label="Фото"
              value={photoCount}
              min={1}
              max={100}
              defaultValue={1}
              disabled={controlsDisabled}
              onChange={setPhotoCount}
            />
            <div className="mt-2 grid grid-cols-2 gap-2">
              <StudioButton
                label="Запустить"
                icon={Play}
                variant="primary"
                disabled={!canStart}
                onClick={start}
              />
              <StudioButton
                label="Отмена"
                icon={Square}
                variant="destructive"
                disabled={!running}
                onClick={cancel}
              />
            </div>
            <p className="text-xs text-white/50 tabular-nums" role="status">
              {running
                ? `Фото: ${workerStates.reduce((sum, state) => sum + state.completedPhotos, 0)} / ${photoCount} · активных воркеров ${activeWorkers} из ${workerCount}`
                : "Ожидание запуска"}
            </p>
            {telemetry ? (
              <p className="text-[11px] text-white/50 tabular-nums" role="status">
                {formatTelemetry(telemetry)}
              </p>
            ) : null}
            {summary ? (
              <p className="text-xs text-white/70" role="status">
                {summary}
              </p>
            ) : null}
            <StudioButton
              label="Копировать отчёт"
              variant="secondary"
              disabled={!report}
              onClick={copyReport}
            />
            {copyStatus ? <p role="status">{copyStatus}</p> : null}
          </StudioSection>
        </div>
      </div>

      <StudioSection title="Превью воркеров" defaultOpen>
        <div className="mb-2 max-w-64">
          <StudioToggle label="Мониторинг экранов" checked={monitoring} onChange={setMonitoring} />
        </div>
        <div className="grid grid-cols-[repeat(auto-fill,minmax(240px,1fr))] gap-4">
          {Array.from({ length: workerCount }, (_, index) => {
            const state = workerStates.find((item) => item.worker === index);
            return (
              <WorkerPreview
                key={`${runKey}-${index}`}
                index={index + 1}
                worker={index}
                running={running}
                monitoring={monitoring}
                state={state}
                registerCanvas={(canvas) => {
                  if (canvas) previewCanvases.current.set(index, canvas);
                  else previewCanvases.current.delete(index);
                }}
                onEnlarge={() => setEnlargedWorker(index)}
              />
            );
          })}
        </div>
      </StudioSection>

      {enlargedWorker !== null ? (
        <PreviewLightbox
          index={enlargedWorker + 1}
          sourceCanvas={previewCanvases.current.get(enlargedWorker) ?? null}
          state={workerStates.find((item) => item.worker === enlargedWorker)}
          onClose={() => setEnlargedWorker(null)}
        />
      ) : null}
    </div>
  );
}

const STAGE_LABELS: Record<BenchmarkWorkerState["stage"], string> = {
  preparing: "Подготовка",
  opening: "Открытие фото",
  ready: "Готов",
  running: "Воспроизведение",
  exporting: "Сохранение",
  confirming: "Подтверждение экспорта",
  completed: "Завершён",
  cleanupPending: "Ожидает очистки Android",
  failed: "Ошибка",
  cancelled: "Отменён",
};

function formatElapsed(from: number, to: number): string {
  const seconds = Math.max(0, Math.floor((to - from) / 1000));
  const minutes = Math.floor(seconds / 60);
  return minutes ? `${minutes}:${String(seconds % 60).padStart(2, "0")}` : `${seconds} с`;
}

const PREVIEW_INTERVAL_MS = 200;

// One outstanding preview request per worker, shared across effect restarts:
// rapid monitoring off/on toggles reuse the in-flight request instead of
// issuing a second one for the same worker.
const pendingPreviewRequests = new Map<number, Promise<ArrayBuffer>>();
const requestPreviewFrame = (worker: number, lastSequence: number): Promise<ArrayBuffer> => {
  const pending = pendingPreviewRequests.get(worker);
  if (pending) return pending;
  const promise = getBenchmarkPreviewFrame(worker, lastSequence).finally(() => {
    if (pendingPreviewRequests.get(worker) === promise) pendingPreviewRequests.delete(worker);
  });
  pendingPreviewRequests.set(worker, promise);
  return promise;
};

function useWorkerFramePolling(worker: number, active: boolean) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [hasFrame, setHasFrame] = useState(false);

  useEffect(() => {
    if (!active) return;
    let disposed = false;
    let timer = 0;
    let inFlight = false;
    // Independent sequence tracking: the backend skips frames the worker
    // preview already received, so unchanged frames cost no pixel transfer.
    let lastSequence = 0;
    const paint = async () => {
      timer = 0;
      const surface = canvasRef.current;
      const context = surface?.getContext("2d", { alpha: false });
      if (disposed || inFlight || !surface || !context) return;
      inFlight = true;
      try {
        const frame = await requestPreviewFrame(worker, lastSequence);
        if (disposed) return;
        if (frame.byteLength >= 16) {
          const header = new DataView(frame);
          const width = header.getUint32(0, true);
          const height = header.getUint32(4, true);
          if (width && height && frame.byteLength === 16 + width * height * 4) {
            const pixels = new Uint8ClampedArray(frame, 16);
            if (surface.width !== width) surface.width = width;
            if (surface.height !== height) surface.height = height;
            context.putImageData(new ImageData(pixels, width, height), 0, 0);
            lastSequence = Number(header.getBigUint64(8, true));
            setHasFrame(true);
          }
        }
      } catch {
        // The display is not ready or has ended: keep the last painted frame.
      } finally {
        inFlight = false;
        if (!disposed) timer = window.setTimeout(paint, PREVIEW_INTERVAL_MS);
      }
    };
    void paint();
    return () => {
      disposed = true;
      if (timer) window.clearTimeout(timer);
    };
  }, [active, worker]);

  return { canvasRef, hasFrame };
}

function WorkerPreview({
  index,
  worker,
  running,
  monitoring,
  state,
  onEnlarge,
  registerCanvas,
}: {
  index: number;
  worker: number;
  running: boolean;
  monitoring: boolean;
  state: BenchmarkWorkerState | undefined;
  onEnlarge: () => void;
  registerCanvas: (canvas: HTMLCanvasElement | null) => void;
}) {
  const { canvasRef, hasFrame } = useWorkerFramePolling(worker, running && monitoring);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (!state || ["completed", "failed", "cancelled"].includes(state.stage)) return;
    const ticker = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(ticker);
  }, [state]);

  useEffect(() => {
    registerCanvas(canvasRef.current);
    return () => registerCanvas(null);
  }, [registerCanvas, hasFrame]);

  return (
    <div className="flex min-w-0 flex-col gap-2">
      <div
        role="button"
        tabIndex={0}
        title="Увеличить"
        onClick={onEnlarge}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === " ") onEnlarge();
        }}
        className={`relative ${FRAME_ASPECT} w-full cursor-zoom-in overflow-hidden rounded-[8px] bg-[#1C1C1E] text-left ring-1 ring-inset transition-colors ${
          running ? "ring-[#FB9F3A]/60" : "ring-white/[0.08] hover:ring-white/25"
        }`}
      >
        <canvas
          ref={canvasRef}
          className={`h-full w-full object-contain ${hasFrame ? "" : "hidden"}`}
        />
        {running && monitoring && hasFrame && state?.stage === "running" && (
          <WorkerPlayback key={state.job} state={state} />
        )}
        {!hasFrame ? (
          <div className="flex h-full w-full items-center justify-center text-white/30">
            <Smartphone size={28} strokeWidth={1.5} />
          </div>
        ) : null}
        <span className="absolute top-2 left-2 rounded-full bg-black/60 px-2 py-0.5 text-[11px] font-medium text-white/80 tabular-nums">
          {`Воркер ${index}`}
        </span>
        {state ? (
          <span
            className={`absolute bottom-2 left-2 rounded-full bg-black/60 px-2 py-0.5 text-[11px] text-white/80 ${
              state.stage === "failed" ? "text-red-300" : ""
            }`}
          >
            {STAGE_LABELS[state.stage]}
          </span>
        ) : null}
      </div>
      {state ? (
        <div className="flex min-w-0 flex-col gap-0.5 px-1 text-[11px] text-white/60">
          <span className="tabular-nums">
            Фото {state.job ?? "—"} · завершено {state.completedPhotos}
          </span>
          <span className="truncate tabular-nums">
            {state.stage === "running" && state.actionName
              ? `Действие ${state.actionIndex}/${state.actionTotal}: ${state.actionName}`
              : STAGE_LABELS[state.stage]}
          </span>
          {state.startedAt ? (
            <span className="tabular-nums">
              {formatElapsed(state.startedAt, state.finishedAt ?? now)}
            </span>
          ) : null}
          {state.error ? (
            <span className="truncate text-red-400" title={state.error}>
              {state.error}
            </span>
          ) : null}
          {state.resultPath ? (
            <span className="truncate" title={state.resultPath}>
              {referenceFileName(state.resultPath)}
            </span>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

function PreviewLightbox({
  index,
  sourceCanvas,
  state,
  onClose,
}: {
  index: number;
  sourceCanvas: HTMLCanvasElement | null;
  state: BenchmarkWorkerState | undefined;
  onClose: () => void;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [hasFrame, setHasFrame] = useState(false);

  // Mirror the tile's canvas locally: the tile keeps the single outstanding
  // preview request for this worker, the lightbox just copies pixels.
  useEffect(() => {
    if (!sourceCanvas) return;
    const repaint = () => {
      const surface = canvasRef.current;
      const context = surface?.getContext("2d", { alpha: false });
      if (!surface || !context || sourceCanvas.width === 0) return;
      if (surface.width !== sourceCanvas.width) surface.width = sourceCanvas.width;
      if (surface.height !== sourceCanvas.height) surface.height = sourceCanvas.height;
      context.drawImage(sourceCanvas, 0, 0);
      setHasFrame(true);
    };
    repaint();
    const ticker = window.setInterval(repaint, PREVIEW_INTERVAL_MS);
    return () => window.clearInterval(ticker);
  }, [sourceCanvas]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div
      className="fixed inset-0 z-50 flex flex-col items-center justify-center gap-4 bg-black/80 p-8"
      role="dialog"
      aria-label={`Превью воркера ${index}`}
      onClick={onClose}
    >
      <div className="flex items-center gap-3 text-sm text-white/80">
        <span className="font-medium tabular-nums">{`Воркер ${index}`}</span>
        {state ? <span>{STAGE_LABELS[state.stage]}</span> : null}
        <StudioIconButton icon={X} label="Закрыть" variant="ghost" onClick={onClose} />
      </div>
      <div
        className={`relative ${FRAME_ASPECT} h-[80vh] w-auto overflow-hidden rounded-[8px] bg-[#1C1C1E] ring-1 ring-inset ring-white/[0.12]`}
      >
        <canvas
          ref={canvasRef}
          className={`h-full w-full object-contain ${hasFrame ? "" : "hidden"}`}
        />
        {!hasFrame ? (
          <div className="flex h-full w-full items-center justify-center text-white/30">
            <Smartphone size={36} strokeWidth={1.5} />
          </div>
        ) : null}
      </div>
    </div>
  );
}

function WorkerPlayback({ state }: { state: BenchmarkWorkerState }) {
  const [finished, setFinished] = useState<Set<number>>(() => new Set());
  const waiting = state.waiting;
  const wait = waiting?.wait;
  return (
    <div className="pointer-events-none absolute inset-x-0 top-0 h-[99.876%]">
      {state.inputs?.map(({ index, dispatch }) =>
        finished.has(dispatch.id) ? null : (
          <StudioInputAnimation
            key={dispatch.id}
            index={index}
            point={{
              x: dispatch.x,
              y: dispatch.y,
              x2: dispatch.x2 ?? undefined,
              y2: dispatch.y2 ?? undefined,
              durationMs: dispatch.durationMs,
            }}
            onEnd={() => setFinished((current) => new Set(current).add(dispatch.id))}
          />
        )
      )}
      {waiting && wait?.region && (
        <div className="absolute inset-0 z-30">
          <Area
            ratio={374 / 805}
            mode={wait.mode}
            initial={wait.region}
            retry={waiting.retryCount}
            confirmed={waiting.stableMs !== null}
            progress={Math.min(
              1,
              (waiting.stableMs ?? 0) / Math.max(300, Math.min(3000, wait.stabilityMs))
            )}
          />
        </div>
      )}
    </div>
  );
}
