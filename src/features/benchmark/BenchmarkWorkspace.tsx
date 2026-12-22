import {
  type BenchmarkChoice,
  BenchmarkChoicePicker,
} from "@features/benchmark/BenchmarkChoicePicker";
import {
  type BenchmarkRunResult,
  type BenchmarkTarget,
  type BenchmarkWorkerState,
  runBenchmark,
} from "@features/benchmark/runBenchmark";
import { MACRO_ICONS, resolveMacroAppearance } from "@features/macro-appearance/macroAppearance";
import { Area } from "@features/meitu/WaitEditor";
import type { MeituTemplateBinding } from "@features/meitu-templates/templateBindings";
import {
  type BenchmarkTelemetry,
  getBenchmarkPreviewFrame,
  getMacroReferencePhoto,
  type MeituBenchmarkInputs,
  pickMeituBenchmarkInputs,
  releaseMeituBenchmarkInputs,
  sampleBenchmarkTelemetry,
} from "@shared/lib/tauri";
import { DESIGN_TOKENS } from "@shared/tokens/designTokens";
import { STUDIO_ACCENTS } from "@shared/tokens/studioAccent";
import {
  type SegmentedOption,
  StudioButton,
  StudioIconButton,
  StudioKnob,
  StudioSegmentedControl,
} from "@shared/ui";
import { StudioInputAnimation } from "@shared/ui/StudioImageSurface";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Copy, Images, type LucideIcon, Play, Plus, Smartphone, Square, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const CARD_COLORS = {
  backgroundColor: DESIGN_TOKENS.colors.panel,
  borderColor: DESIGN_TOKENS.colors.divider,
};
const BENCHMARK_MODES: SegmentedOption<"scenarios" | "templates">[] = [
  { value: "scenarios", label: "Сценарии", disabled: true },
  { value: "templates", label: "Шаблоны" },
];
// Actual Android frame aspect ratio of the Meitu worker display.
const FRAME_ASPECT = "aspect-[374/806]";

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

export function BenchmarkWorkspace({ templates }: { templates: MeituTemplateBinding[] }) {
  const processing = useEditorStore((state) => state.isProcessing);
  const [templateId, setTemplateId] = useState<string | null>(null);
  const [distinctInputs, setDistinctInputs] = useState<MeituBenchmarkInputs | null>(null);
  const [pickingDistinct, setPickingDistinct] = useState(false);
  const [referencePath, setReferencePath] = useState<string | null>(null);
  const [referenceError, setReferenceError] = useState("");
  const [photoCount, setPhotoCount] = useState(1);
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<BenchmarkProgress>(INITIAL_PROGRESS);
  const { worker: workerState, confirmed, percent } = progress;
  const [summary, setSummary] = useState("");
  const [summaryError, setSummaryError] = useState(false);
  const [report, setReport] = useState("");
  const [copiedText, setCopiedText] = useState("");
  const [copyStatus, setCopyStatus] = useState("");
  const [copying, setCopying] = useState(false);
  const copyInFlight = useRef(false);
  const [cancelRequested, setCancelRequested] = useState(false);
  const [telemetry, setTelemetry] = useState<BenchmarkTelemetry | null>(null);
  const [runKey, setRunKey] = useState(0);
  const [runInfo, setRunInfo] = useState<{
    total: number;
    started: number;
    finished?: number;
    successful?: boolean;
  }>();
  const [enlarged, setEnlarged] = useState(false);
  const abortRef = useRef<AbortController | null>(null);
  const previewCanvas = useRef<HTMLCanvasElement | null>(null);
  const registerCanvas = useCallback((canvas: HTMLCanvasElement | null) => {
    previewCanvas.current = canvas;
  }, []);
  const selectedTemplate = templates.find((item) => item.id === templateId);
  const controlsDisabled = processing || running || pickingDistinct;
  const canStart =
    Boolean(selectedTemplate && (distinctInputs || referencePath)) && !controlsDisabled;
  const count = distinctInputs?.inputs.length ?? photoCount;

  const start = () => {
    if (!selectedTemplate || !canStart || abortRef.current || copyInFlight.current) return;
    const distinct = distinctInputs ?? undefined;
    const inputs =
      distinct?.inputs.map((input) => input.name) ?? (referencePath ? [referencePath] : []);
    if (!inputs.length) return;
    const target: BenchmarkTarget = {
      kind: "templateProbe",
      meituName: selectedTemplate.meituName,
      distinct,
    };
    const controller = new AbortController();
    abortRef.current = controller;
    setRunning(true);
    setSummary("");
    setSummaryError(false);
    setReport("");
    setCopiedText("");
    setCopyStatus("");
    setCancelRequested(false);
    setProgress(INITIAL_PROGRESS);
    setTelemetry(null);
    setRunKey((key) => key + 1);
    setRunInfo({ total: count, started: performance.now() });
    void runBenchmark(
      target,
      inputs,
      1,
      count,
      controller.signal,
      () => undefined,
      (states) => {
        const worker = states.find((state) => state.worker === 0);
        if (worker) setProgress((current) => updateBenchmarkProgress(current, worker, count));
      },
      true,
      setTelemetry,
      setReport
    )
      .then((result) => {
        const missingConfirmation = result.confirmedExports < result.completed;
        const hasError =
          result.failures.length > 0 || Boolean(result.restoreFailed) || missingConfirmation;
        const successful =
          result.confirmedExports === result.photos && !result.cancelled && !hasError;
        setProgress((current) => ({ ...current, confirmed: result.confirmedExports }));
        setRunInfo((current) => current && { ...current, successful });
        setSummaryError(hasError);
        if (result.failures.length) {
          setSummary(result.failures[0]);
        } else if (result.restoreFailed) {
          setSummary("Не удалось восстановить анимации Android.");
        } else if (missingConfirmation) {
          setSummary("Не все сохранённые фото подтверждены Android.");
        } else if (result.photos > 1) {
          setSummary(formatSummary(result));
        } else if (result.resultPaths[0]) {
          setSummary("Шаблон применён. Фото сохранено.");
        } else if (result.cancelled) {
          setSummary("Замер отменён. Сохранённого результата нет.");
        } else {
          setSummary(result.failures[0] ?? "Подтверждённого результата нет. Подробности в логе.");
        }
      })
      .catch((error: unknown) => {
        setSummaryError(true);
        setSummary(`Ошибка замера: ${error instanceof Error ? error.message : String(error)}`);
      })
      .finally(() => {
        const finished = performance.now();
        setRunInfo((current) => current && { ...current, finished });
        abortRef.current = null;
        if (distinct) {
          setDistinctInputs(null);
          void releaseMeituBenchmarkInputs(distinct.selectionId, "").catch(() => undefined);
        }
        setRunning(false);
      });
  };

  const clearSelection = () => {
    if (!distinctInputs) return;
    setDistinctInputs(null);
    void releaseMeituBenchmarkInputs(distinctInputs.selectionId, "").catch(() => undefined);
  };

  const addPhotos = () => {
    setPickingDistinct(true);
    void pickMeituBenchmarkInputs()
      .then((picked) => {
        if (!picked) return;
        clearSelection();
        setDistinctInputs(picked);
        setSummary("");
        setSummaryError(false);
      })
      .catch((error: unknown) => {
        setReport("");
        setCopiedText("");
        setCopyStatus("");
        setSummaryError(true);
        setSummary(String(error));
      })
      .finally(() => setPickingDistinct(false));
  };

  useEffect(() => {
    let active = true;
    getMacroReferencePhoto()
      .then((path) => {
        if (active) setReferencePath(path);
      })
      .catch((error: unknown) => {
        if (active) setReferenceError(String(error));
      });
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    if (!running) return;
    let disposed = false;
    const tick = async () => {
      try {
        const sample = await sampleBenchmarkTelemetry();
        if (!disposed) setTelemetry(sample);
      } catch {
        // The sampler may not be ready until batch preparation starts.
      }
    };
    void tick();
    const timer = window.setInterval(tick, 1000);
    return () => {
      disposed = true;
      window.clearInterval(timer);
    };
  }, [running]);

  const statusError =
    (summaryError ? summary : "") ||
    workerState?.error ||
    (!running && !referencePath && !distinctInputs ? referenceError : "");
  const statusText = running
    ? workerState
      ? workerState.stage === "completed" &&
        workerState.completedPhotos === (runInfo?.total ?? count)
        ? "Завершение"
        : workerStageLabel(workerState)
      : "Подготовка"
    : statusError
      ? "Ошибка замера"
      : summary || (selectedTemplate ? "Ожидание запуска" : "Выберите шаблон");
  const copyText =
    !running && (runInfo?.finished !== undefined || statusError)
      ? report || statusError || summary
      : "";
  const canCopy = Boolean(copyText && copyText !== copiedText);

  const copyResult = async () => {
    if (!canCopy || copyInFlight.current || abortRef.current) return;
    copyInFlight.current = true;
    setCopying(true);
    setCopyStatus("");
    try {
      await navigator.clipboard.writeText(copyText);
      setCopiedText(copyText);
      setCopyStatus("Скопировано");
    } catch {
      setCopyStatus("Не удалось скопировать. Повторите попытку.");
    } finally {
      copyInFlight.current = false;
      setCopying(false);
    }
  };

  const stop = () => {
    const controller = abortRef.current;
    if (!controller || controller.signal.aborted) return;
    controller.abort();
    setCancelRequested(true);
  };

  const action: BenchmarkRingAction = running
    ? {
        icon: Square,
        label: cancelRequested ? "Остановка…" : "Отменить замер",
        disabled: cancelRequested,
        onClick: stop,
      }
    : canCopy
      ? {
          icon: Copy,
          label: copying ? "Копирование…" : report ? "Копировать отчёт" : "Копировать результат",
          disabled: copying,
          onClick: () => void copyResult(),
        }
      : { icon: Play, label: "Запустить замер", disabled: !canStart, onClick: start };
  const templateChoices: BenchmarkChoice[] = templates.map((template) => {
    const appearance = resolveMacroAppearance(template.appearance);
    return {
      id: template.id,
      name: template.meituName,
      icon: MACRO_ICONS[appearance.icon].icon,
      accent: appearance.color,
    };
  });
  const referenceSrc = referencePath ? convertFileSrc(referencePath) : null;

  return (
    <div className="@container mx-auto max-w-4xl">
      <header className="mb-4 flex flex-col gap-4 @xl:flex-row @xl:items-end @xl:justify-between">
        <div className="min-w-0">
          <p className="text-xs font-medium tracking-wide text-white/35">APRICOT / БЕНЧМАРК</p>
          <h1 className="mt-3 text-3xl font-semibold tracking-tight">Замер шаблона</h1>
          <p className="mt-2 text-sm text-white/50">Примените шаблон Meitu к серии фото.</p>
        </div>
        <div className="shrink-0 self-start @xl:self-end" role="group" aria-label="Режим бенчмарка">
          <StudioSegmentedControl
            options={BENCHMARK_MODES}
            value="templates"
            onChange={() => undefined}
          />
        </div>
      </header>

      <div className="grid items-start gap-4 @xl:grid-cols-[minmax(0,1fr)_auto] @xl:items-stretch">
        <div className="flex min-w-0 flex-col gap-4 @xl:min-h-0">
          <section
            aria-label="Параметры замера"
            className="flex min-w-0 flex-col divide-y divide-white/[0.08] rounded-xl border px-4 @xl:min-h-0 @xl:flex-1"
            style={CARD_COLORS}
          >
            <div className="flex min-w-0 flex-col gap-2 py-3 @xl:min-h-0 @xl:flex-1">
              <h2 className="shrink-0 text-sm font-medium text-white/90">Шаблоны</h2>
              <div className="@xl:relative @xl:min-h-0 @xl:flex-1">
                <div className="@xl:absolute @xl:inset-0">
                  <BenchmarkChoicePicker
                    choices={templateChoices}
                    selectedId={templateId}
                    disabled={controlsDisabled}
                    emptyText="Добавьте привязку на вкладке «Шаблоны»."
                    onSelect={setTemplateId}
                  />
                </div>
              </div>
            </div>
            <div className="flex min-w-0 shrink-0 flex-col gap-2 py-3">
              <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-2">
                  <StudioKnob
                    label="Количество фото"
                    value={count}
                    min={1}
                    max={100}
                    step={1}
                    disabled={controlsDisabled || Boolean(distinctInputs)}
                    inline={{
                      icon: (
                        <Images
                          size={16}
                          strokeWidth={1.5}
                          color={STUDIO_ACCENTS.sky}
                          aria-hidden="true"
                        />
                      ),
                      text: String(count),
                      title: "Количество фото",
                    }}
                    onChange={setPhotoCount}
                  />
                  {referenceSrc ? (
                    <img
                      src={referenceSrc}
                      alt="Эталонное фото"
                      draggable={false}
                      className="size-8 shrink-0 rounded-lg object-cover ring-1 ring-inset ring-white/[0.08]"
                    />
                  ) : !referenceError ? (
                    <p className="text-xs text-white/50" role="status">
                      Загрузка эталона…
                    </p>
                  ) : null}
                </div>
                <div className="ml-auto flex items-center gap-2">
                  <StudioButton
                    label={pickingDistinct ? "Загрузка…" : "Добавить фото"}
                    description="Выберите четыре разных JPEG для замера на своих снимках"
                    icon={Plus}
                    variant="secondary"
                    disabled={controlsDisabled}
                    onClick={addPhotos}
                  />
                  {distinctInputs && (
                    <StudioIconButton
                      icon={X}
                      label="Убрать выбранные фото"
                      variant="ghost"
                      disabled={controlsDisabled}
                      onClick={clearSelection}
                    />
                  )}
                </div>
              </div>
              {distinctInputs && (
                <p className="text-xs text-white/60 tabular-nums">Выбрано 4 разных JPEG</p>
              )}
            </div>
          </section>

          <div className="min-w-0 shrink-0">
            <BenchmarkRunInfo
              total={runInfo?.total ?? count}
              confirmed={confirmed}
              estimatedPercent={percent}
              running={running}
              status={statusText}
              error={statusError.replace(/^\s*воркер 1[,:]\s*/iu, "")}
              action={action}
              clipboardStatus={copyStatus}
              detail={telemetry ? formatTelemetry(telemetry) : undefined}
              started={runInfo?.started}
              finished={runInfo?.finished}
              successful={runInfo?.successful ?? false}
            />
          </div>
        </div>

        <div
          key={runKey}
          className="mx-auto w-[min(100%,clamp(10.5rem,28dvh,13.5rem))] self-start @xl:col-start-2 @xl:row-start-1 @xl:w-[clamp(10.5rem,28dvh,13.5rem)]"
        >
          <WorkerPreview
            worker={0}
            running={running}
            state={workerState}
            registerCanvas={registerCanvas}
            onEnlarge={() => setEnlarged(true)}
          />
        </div>
      </div>

      {enlarged && (
        <PreviewLightbox
          sourceCanvas={previewCanvas.current}
          state={workerState}
          onClose={() => setEnlarged(false)}
        />
      )}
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

const TEMPLATE_PHASE_LABELS: Record<NonNullable<BenchmarkWorkerState["templatePhase"]>, string> = {
  openingRetouch: "Открытие ретуши",
  openingTemplates: "Открытие шаблонов",
  applying: "Применение шаблона",
};

function workerStageLabel(state: BenchmarkWorkerState): string {
  if (state.stage === "running" && state.templatePhase) {
    return TEMPLATE_PHASE_LABELS[state.templatePhase];
  }
  return STAGE_LABELS[state.stage];
}

type BenchmarkProgress = {
  worker?: BenchmarkWorkerState;
  confirmed: number;
  percent: number;
};

const INITIAL_PROGRESS: BenchmarkProgress = { confirmed: 0, percent: 0 };

function photoMilestone(worker: BenchmarkWorkerState): number {
  switch (worker.stage) {
    case "preparing":
      return 2;
    case "opening":
      return 5;
    case "ready":
      return 28;
    case "running":
      if (worker.templatePhase === "openingRetouch") return 32;
      if (worker.templatePhase === "openingTemplates") return 40;
      return 48;
    case "exporting":
      return 85;
    case "confirming":
      return 95;
    default:
      return 0;
  }
}

function updateBenchmarkProgress(
  current: BenchmarkProgress,
  worker: BenchmarkWorkerState,
  total: number
): BenchmarkProgress {
  // The runner emits completed once at host storage and again after confirmation.
  // Only confirming -> completed verifies the photo, not writing the JPEG alone.
  const verified =
    worker.stage === "completed" &&
    current.worker?.stage === "confirming" &&
    current.worker.job === worker.job;
  const confirmed = Math.min(total, current.confirmed + Number(verified));
  // These are reached phase milestones, not elapsed-time predictions. Keep the
  // high-water mark if a worker retries an earlier phase or ends with an error.
  const fraction = (100 * confirmed + photoMilestone(worker)) / total;
  const precision = total >= 10 ? 10 : 1;
  const estimate = Math.floor(fraction * precision) / precision;
  return { worker, confirmed, percent: Math.min(99, Math.max(current.percent, estimate)) };
}

function formatElapsed(from: number, to: number): string {
  const seconds = Math.max(0, Math.floor((to - from) / 1000));
  const minutes = Math.floor(seconds / 60);
  return minutes ? `${minutes}:${String(seconds % 60).padStart(2, "0")}` : `${seconds} с`;
}

type BenchmarkRingAction = {
  icon: LucideIcon;
  label: string;
  disabled: boolean;
  onClick: () => void;
};

function BenchmarkRunInfo({
  confirmed,
  estimatedPercent,
  total,
  running,
  status,
  error,
  action,
  clipboardStatus,
  detail,
  started,
  finished,
  successful,
}: {
  confirmed: number;
  estimatedPercent: number;
  total: number;
  running: boolean;
  status: string;
  error: string;
  action: BenchmarkRingAction;
  clipboardStatus: string;
  detail?: string;
  started?: number;
  finished?: number;
  successful: boolean;
}) {
  const [now, setNow] = useState(() => performance.now());
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setNow(performance.now()), 1000);
    return () => window.clearInterval(timer);
  }, [running]);

  // All exports can be confirmed before the batch finalizes its cleanup.
  const complete =
    successful && !running && finished !== undefined && !error && confirmed === total;
  const percent = started === undefined ? 0 : complete ? 100 : estimatedPercent;
  const statusLabel = started === undefined ? status : `${status} · ${percent}%`;
  const elapsed = started === undefined ? "" : formatElapsed(started, finished ?? now);
  const colors = error
    ? "border-red-400/20 bg-red-400/5 text-red-300"
    : running
      ? "border-amber-400/20 bg-amber-400/5 text-amber-300"
      : complete
        ? "border-emerald-400/20 bg-emerald-400/5 text-emerald-300"
        : "text-white/80";

  return (
    <div
      className={`flex min-h-16 min-w-0 items-center gap-3 rounded-xl border px-3 py-2 transition-colors duration-200 motion-reduce:transition-none ${colors}`}
      style={error || running || complete ? undefined : CARD_COLORS}
    >
      <div className="relative size-10 shrink-0 [&>button]:size-full [&>button]:rounded-full [&>button]:text-current [&>button]:focus-visible:outline-2 [&>button]:focus-visible:outline-offset-2 [&>button]:focus-visible:outline-current">
        <svg
          className="pointer-events-none absolute inset-0 size-full -rotate-90"
          viewBox="0 0 36 36"
          role="progressbar"
          aria-label="Обработано фото"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent}
        >
          <circle
            cx="18"
            cy="18"
            r="15"
            fill="none"
            stroke="currentColor"
            strokeWidth="2.5"
            opacity=".18"
            className="transition-colors duration-200 motion-reduce:transition-none"
          />
          {percent > 0 && (
            <circle
              cx="18"
              cy="18"
              r="15"
              pathLength="100"
              fill="none"
              stroke="currentColor"
              strokeWidth="2.5"
              strokeLinecap="round"
              strokeDasharray="100"
              strokeDashoffset={100 - percent}
              className="transition-colors duration-200 motion-reduce:transition-none"
            />
          )}
        </svg>
        <StudioIconButton
          icon={action.icon}
          label={action.label}
          disabled={action.disabled}
          onClick={action.onClick}
          variant="ghost"
        />
      </div>
      <span className="sr-only" role="status">
        {clipboardStatus}
      </span>
      <div className="min-w-0 flex-1 text-xs leading-4">
        <p
          className="truncate font-medium"
          title={detail ? `${statusLabel}\n${detail}` : statusLabel}
          role="status"
        >
          {statusLabel}
        </p>
        <p className="text-current tabular-nums opacity-75">
          Подтверждено {confirmed} из {total}
          {elapsed ? ` · ${elapsed}` : ""}
        </p>
        {error && (
          <p className="truncate text-left" title={error}>
            {error}
          </p>
        )}
      </div>
    </div>
  );
}

const PREVIEW_INTERVAL_MS = 200;

// One outstanding preview request per worker, shared across effect restarts.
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
  worker,
  running,
  state,
  onEnlarge,
  registerCanvas,
}: {
  worker: number;
  running: boolean;
  state: BenchmarkWorkerState | undefined;
  onEnlarge: () => void;
  registerCanvas: (canvas: HTMLCanvasElement | null) => void;
}) {
  const { canvasRef, hasFrame: visibleFrame } = useWorkerFramePolling(worker, running);
  useEffect(() => {
    registerCanvas(canvasRef.current);
    return () => registerCanvas(null);
  }, [registerCanvas, visibleFrame]);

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
          className={`h-full w-full object-contain ${visibleFrame ? "" : "hidden"}`}
        />
        {running && visibleFrame && state?.stage === "running" && (
          <WorkerPlayback key={state.job} state={state} />
        )}
        {!visibleFrame ? (
          <div className="flex h-full w-full flex-col items-center justify-center gap-2 px-2 text-center text-xs text-white/45">
            <Smartphone size={24} strokeWidth={1.5} aria-hidden="true" />
            <span>{running ? "Ожидание кадра" : "Ожидание запуска"}</span>
            <span className="text-[11px] text-white/30 tabular-nums">374 × 806</span>
          </div>
        ) : null}
      </div>
    </div>
  );
}

function PreviewLightbox({
  sourceCanvas,
  state,
  onClose,
}: {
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
      aria-label="Увеличенное превью"
      onClick={onClose}
    >
      <div className="flex items-center gap-3 text-sm text-white/80">
        <span className="font-medium">Превью</span>
        {state ? <span>{workerStageLabel(state)}</span> : null}
        <StudioIconButton icon={X} label="Закрыть" variant="ghost" onClick={onClose} />
      </div>
      <div
        className={`relative ${FRAME_ASPECT} h-[80vh] w-auto overflow-hidden rounded-[8px] bg-[#1C1C1E] ring-1 ring-inset ring-white/[0.12]`}
      >
        <canvas
          ref={canvasRef}
          className={`h-full w-full object-contain ${hasFrame ? "" : "hidden"}`}
        />
        {hasFrame && state?.stage === "running" && state.templatePhase && (
          <WorkerPlayback key={state.job} state={state} />
        )}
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
  const [oldestTap] = useState(() => Date.now() - 400);
  const waiting = state.waiting;
  const wait = waiting?.wait;
  return (
    <div className="pointer-events-none absolute inset-x-0 top-0 h-[99.876%]">
      {state.inputs?.map(({ index, dispatch, receivedAt }) =>
        finished.has(dispatch.id) || (receivedAt !== undefined && receivedAt < oldestTap) ? null : (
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
