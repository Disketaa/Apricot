import {
  type BenchmarkChoice,
  BenchmarkChoicePicker,
} from "@features/benchmark/BenchmarkChoicePicker";
import { MAX_TEMPLATE_WORKERS, resolveBenchmarkInputs } from "@features/benchmark/benchmarkInputs";
import {
  type BenchmarkRunResult,
  type BenchmarkTarget,
  type BenchmarkWorkerState,
  runBenchmark,
} from "@features/benchmark/runBenchmark";
import { MACRO_ICONS, resolveMacroAppearance } from "@features/macro-appearance/macroAppearance";
import { loadMacros } from "@features/meitu/macroModel";
import { Area } from "@features/meitu/WaitEditor";
import type { MeituTemplateBinding } from "@features/meitu-templates/templateBindings";
import { WORKER_ANIMALS } from "@features/project-macros/ProjectApplyAction";
import {
  type BenchmarkTelemetry,
  getBenchmarkPreviewFrame,
  getMacroReferencePhoto,
  MAX_MEITU_WORKERS,
  type MeituBenchmarkInputs,
  pickMeituBenchmarkInputs,
  pickPhotos,
  releaseMeituBenchmarkInputs,
  sampleBenchmarkTelemetry,
} from "@shared/lib/tauri";
import { useCopyReport } from "@shared/lib/useCopyReport";
import { STUDIO_ACCENTS } from "@shared/tokens/studioAccent";
import {
  StudioButton,
  StudioIconButton,
  StudioKnob,
  StudioSegmentedControl,
  StudioToggle,
} from "@shared/ui";
import { StudioInputAnimation } from "@shared/ui/StudioImageSurface";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Check, Copy, Images, Layers, Play, Plus, Smartphone, Square, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const WORKERS_STORAGE_KEY = "apricot.benchmarkWorkers";
const MODE_ENTRY =
  "motion-safe:animate-[screen-enter_180ms_ease-out_both] motion-safe:translate-y-0 motion-safe:transition-[translate] motion-safe:duration-180 motion-safe:ease-out motion-safe:starting:translate-y-1";
type BenchmarkMode = "scenarios" | "templates" | "templateMacro";
const BENCHMARK_MODES: { value: BenchmarkMode; label: string }[] = [
  { value: "scenarios", label: "Сценарии" },
  { value: "templates", label: "Шаблоны" },
  { value: "templateMacro", label: "Шаблон через сценарий (параллельно)" },
];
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

export function BenchmarkWorkspace({ templates }: { templates: MeituTemplateBinding[] }) {
  const processing = useEditorStore((state) => state.isProcessing);
  const [mode, setMode] = useState<BenchmarkMode>("scenarios");
  const [templateId, setTemplateId] = useState<string | null>(null);
  const [distinctInputs, setDistinctInputs] = useState<MeituBenchmarkInputs | null>(null);
  const [pickingDistinct, setPickingDistinct] = useState(false);
  const templateMode = mode === "templates";
  const templateMacroMode = mode === "templateMacro";
  const selectedTemplate = templates.find((item) => item.id === templateId);
  const [runMode, setRunMode] = useState<BenchmarkMode>("scenarios");
  const showingRun = runMode === mode;
  const [scenarios] = useState(loadMacros);
  const [scenarioId, setScenarioId] = useState<string | null>(null);
  const selectedScenario = scenarios.find((item) => item.id === scenarioId);
  const [referencePath, setReferencePath] = useState<string | null>(null);
  const [extraSourcePaths, setExtraSourcePaths] = useState<string[]>([]);
  const [referenceError, setReferenceError] = useState("");
  const [scenarioWorkers, setScenarioWorkers] = useState(loadWorkerCount);
  const [templateWorkers, setTemplateWorkers] = useState(1);
  const [templateMacroWorkers, setTemplateMacroWorkers] = useState(1);
  const workerCount = templateMode
    ? templateWorkers
    : templateMacroMode
      ? templateMacroWorkers
      : scenarioWorkers;
  const [photoCount, setPhotoCount] = useState(1);
  const [running, setRunning] = useState(false);
  const [activeWorkers, setActiveWorkers] = useState(0);
  const [workerStates, setWorkerStates] = useState<BenchmarkWorkerState[]>([]);
  const [summary, setSummary] = useState("");
  const [report, setReport] = useState("");
  const { copyStatus, setCopyStatus, copyReport } = useCopyReport();
  const [monitoring, setMonitoring] = useState(true);
  const [telemetry, setTelemetry] = useState<BenchmarkTelemetry | null>(null);
  const [runKey, setRunKey] = useState(0);
  const [enlargedWorker, setEnlargedWorker] = useState<number | null>(null);
  const abortRef = useRef<AbortController | null>(null);
  // Tile canvases by worker index: the lightbox mirrors the tile's canvas so
  // each worker keeps exactly one outstanding preview request.
  const previewCanvases = useRef(new Map<number, HTMLCanvasElement>());

  const start = (applyTemplate = false, distinct?: MeituBenchmarkInputs) => {
    if (processing || (!distinct && !referencePath) || abortRef.current) return;
    if (distinct && (!templateMode || !applyTemplate)) return;
    let target: BenchmarkTarget;
    if (templateMode && selectedTemplate) {
      target = {
        kind: "templateProbe",
        meituName: selectedTemplate.meituName,
        apply: applyTemplate,
        distinct,
      };
    } else if (templateMacroMode && selectedTemplate && selectedScenario) {
      target = {
        kind: "templateMacro",
        meituName: selectedTemplate.meituName,
        scenario: selectedScenario,
      };
    } else if (mode === "scenarios" && selectedScenario) {
      target = { kind: "scenario", scenario: selectedScenario };
    } else {
      return;
    }
    const inputPaths = distinct
      ? distinct.inputs.map((input, job) => `${job + 1}. ${input.name}`)
      : templateMode
        ? [referencePath!]
        : resolveBenchmarkInputs(referencePath!, extraSourcePaths);
    setRunMode(mode);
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
      target,
      inputPaths,
      templateMode && (!applyTemplate || distinct) ? 1 : workerCount,
      distinct ? 4 : templateMode && !applyTemplate ? 1 : photoCount,
      controller.signal,
      setActiveWorkers,
      setWorkerStates,
      monitoring,
      setTelemetry,
      setReport
    )
      .then((result) => {
        if (!templateMode || (applyTemplate && result.photos > 1)) {
          setSummary(formatSummary(result));
        } else if (applyTemplate && result.resultPaths[0]) {
          const warning = result.failures.length ? " Подробности в логе." : "";
          setSummary(
            `Шаблон применён. Результат в кэше бенчмарка: ${referenceFileName(result.resultPaths[0])}.${warning}`
          );
        } else if (result.cancelled) {
          setSummary("Проверка отменена. Сохранённого результата нет.");
        } else if (applyTemplate) {
          setSummary(result.failures[0] ?? "Подтверждённого результата нет. Подробности в логе.");
        } else if (result.templateProbe) {
          const probe = result.templateProbe;
          const marker = probe.alreadyApplied ? " Маркер уже присутствует." : "";
          const warning = result.failures.length ? " Подробности очистки в отчёте." : "";
          setSummary(
            `Карточка найдена на дисплее ${probe.displayId}.${marker} Фото не сохранялось.${warning}`
          );
        } else {
          setSummary(result.failures[0] ?? "Проверка не нашла карточку. Фото не сохранялось.");
        }
      })
      .catch((error: unknown) =>
        setSummary(`Ошибка замера: ${error instanceof Error ? error.message : String(error)}`)
      )
      .finally(() => {
        abortRef.current = null;
        if (distinct) {
          setDistinctInputs(null);
          void releaseMeituBenchmarkInputs(distinct.selectionId, "").catch(() => undefined);
        }
        setRunning(false);
        setActiveWorkers(0);
      });
  };

  const cancel = () => {
    abortRef.current?.abort();
  };

  // Normally the bundled reference stays first. If it failed to load, the
  // first explicit selection in Scenarios supplies the missing reference.
  const addExtraPhotos = () => {
    void pickPhotos().then(
      (photos) => {
        if (!photos.length) return;
        setReferenceError("");
        const paths = photos.map((photo) => photo.path);
        const first = referencePath ?? paths[0];
        if (!referencePath) setReferencePath(first);
        setExtraSourcePaths((current) =>
          resolveBenchmarkInputs(first, [...current, ...paths]).slice(1)
        );
      },
      () => setReferenceError("Не удалось выбрать фото.")
    );
  };

  useEffect(() => {
    saveWorkerCount(scenarioWorkers);
  }, [scenarioWorkers]);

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

  const canStart =
    Boolean(
      referencePath &&
      (templateMode || selectedScenario) &&
      (!(templateMode || templateMacroMode) || selectedTemplate)
    ) &&
    !processing &&
    !running;
  const previewWorkerCount = workerCount;
  const controlsDisabled = processing || running;
  const referenceSrc = referencePath ? convertFileSrc(referencePath) : null;
  const modeSummary = showingRun ? summary : "";
  const fullReport = showingRun && report.trim() ? report : "";
  const shortStatus =
    modeSummary ||
    (templateMode
      ? running
        ? `Фото обработано: ${workerStates.reduce((sum, state) => sum + state.completedPhotos, 0)} · активных воркеров ${activeWorkers}`
        : !referencePath
          ? referenceError
            ? "Нет эталонного фото. Добавьте его в «Сценариях»."
            : "Загрузка эталонного фото…"
          : "Каждый запуск использует одно и то же эталонное фото. «Только найти» выполняется один раз."
      : running
        ? `Фото: ${workerStates.reduce((sum, state) => sum + state.completedPhotos, 0)} / ${photoCount} · активных воркеров ${activeWorkers} из ${workerCount}`
        : "Ожидание запуска");
  const statusText =
    !templateMode && showingRun && telemetry
      ? `${shortStatus} · ${formatTelemetry(telemetry)}`
      : shortStatus;
  const copyText = fullReport || modeSummary || referenceError || (running ? statusText : "");
  const workerAnimal = WORKER_ANIMALS[previewWorkerCount - 1] ?? WORKER_ANIMALS[0];
  const WorkerIcon = workerAnimal.icon;
  const templateChoices: BenchmarkChoice[] = templates.map((template) => ({
    id: template.id,
    name: template.meituName,
    icon: Layers,
  }));
  const scenarioChoices: BenchmarkChoice[] = scenarios.map((scenario) => {
    const appearance = resolveMacroAppearance(scenario.appearance);
    return {
      id: scenario.id,
      name: scenario.name,
      icon: MACRO_ICONS[appearance.icon].icon,
      accent: appearance.color,
    };
  });
  const templatePicker = (
    <BenchmarkChoicePicker
      choices={templateChoices}
      selectedId={templateId}
      disabled={controlsDisabled}
      dialogTitle="Все шаблоны"
      emptyText="Добавьте привязку на вкладке «Шаблоны»."
      onSelect={setTemplateId}
      tiles
    />
  );

  return (
    <div className="@container mx-auto max-w-4xl">
      <header className="flex flex-col gap-4 @xl:flex-row @xl:items-end @xl:justify-between">
        <div className="min-w-0">
          <p className="text-xs font-medium tracking-wide text-white/35">APRICOT / БЕНЧМАРК</p>
          <div key={mode} className={MODE_ENTRY}>
            <h1 className="mt-4 text-3xl font-semibold tracking-tight">
              {templateMode || templateMacroMode ? "Замер шаблона" : "Замер сценария"}
            </h1>
            <p className="mt-2 text-sm text-white/45">
              {templateMode
                ? "Примените шаблон к серии фото в нескольких профилях Meitu."
                : templateMacroMode
                  ? "На тапе выбора шаблона задайте «До результата» и выделите область внутри фото."
                  : "Выберите сценарий и запустите замер на эталонном фото с несколькими профилями Meitu."}
            </p>
          </div>
        </div>
        <div className="shrink-0 self-start @xl:self-end" role="group" aria-label="Режим бенчмарка">
          <StudioSegmentedControl
            options={BENCHMARK_MODES}
            value={mode}
            disabled={controlsDisabled}
            onChange={(next) => {
              setEnlargedWorker(null);
              setMode(next);
            }}
          />
        </div>
      </header>

      <section
        aria-label="Настройки бенчмарка"
        className="mt-10 rounded-xl border border-white/[0.08] bg-[#171719]"
      >
        <div className={`grid gap-5 p-6 ${templateMode ? "" : "@2xl:grid-cols-2 @2xl:gap-6"}`}>
          <div key={mode} className={`flex min-w-0 flex-col gap-2 ${MODE_ENTRY}`}>
            <h2 className="text-sm font-medium text-white/90">
              {templateMode ? "Шаблон" : "Сценарий"}
            </h2>
            {templateMode ? (
              templatePicker
            ) : (
              <BenchmarkChoicePicker
                choices={scenarioChoices}
                selectedId={scenarioId}
                disabled={controlsDisabled}
                dialogTitle="Все сценарии"
                emptyText="Сохранённых сценариев нет."
                onSelect={setScenarioId}
              />
            )}
            {templateMacroMode && (
              <>
                <h2 className="mt-2 text-sm font-medium text-white/90">Шаблон</h2>
                {templatePicker}
              </>
            )}
            {templateMode && (
              <div className="flex flex-wrap gap-2">
                <StudioButton
                  label="Выбрать 4 JPEG для теста"
                  variant="secondary"
                  disabled={controlsDisabled || pickingDistinct}
                  onClick={() => {
                    setPickingDistinct(true);
                    void pickMeituBenchmarkInputs()
                      .then((picked) => {
                        if (picked) setDistinctInputs(picked);
                      })
                      .catch((error: unknown) => setSummary(String(error)))
                      .finally(() => setPickingDistinct(false));
                  }}
                />
                {distinctInputs && (
                  <StudioButton
                    label="Тест: 4 выбранных JPEG · 1 воркер"
                    variant="secondary"
                    disabled={controlsDisabled || pickingDistinct || !selectedTemplate}
                    onClick={() => start(true, distinctInputs)}
                  />
                )}
              </div>
            )}
            {templateMode && !referencePath ? (
              <div className="self-start">
                <StudioButton
                  label="К эталонному фото в «Сценариях»"
                  alignLeft
                  variant="text"
                  disabled={controlsDisabled}
                  onClick={() => {
                    setEnlargedWorker(null);
                    setMode("scenarios");
                  }}
                />
              </div>
            ) : null}
          </div>

          {!templateMode ? (
            <div className="flex min-w-0 flex-col gap-2">
              <h2 className="text-sm font-medium text-white/90">Эталонное фото</h2>
              <div className="flex min-w-0 flex-wrap items-center gap-3">
                {referenceError ? (
                  <p className="min-w-0 flex-1 text-xs wrap-anywhere text-red-400" role="alert">
                    {referenceError}
                  </p>
                ) : referenceSrc ? (
                  <div className="flex min-w-0 flex-1 basis-32 items-center gap-3">
                    <img
                      src={referenceSrc}
                      alt=""
                      draggable={false}
                      className="h-12 w-9 shrink-0 rounded-lg object-cover ring-1 ring-inset ring-white/[0.08]"
                    />
                    <span
                      className="min-w-0 truncate text-xs text-white/80"
                      title={referencePath ?? ""}
                    >
                      {referencePath ? referenceFileName(referencePath) : ""}
                    </span>
                  </div>
                ) : (
                  <p className="text-xs text-white/50">Загрузка эталонного фото…</p>
                )}
                {referencePath || referenceError ? (
                  <div className="shrink-0">
                    <StudioButton
                      label={referencePath ? "Добавить фото" : "Выбрать эталонное фото"}
                      icon={Plus}
                      variant="secondary"
                      disabled={controlsDisabled}
                      onClick={addExtraPhotos}
                    />
                  </div>
                ) : null}
              </div>
              {referencePath && extraSourcePaths.length ? (
                <div className="flex min-w-0 flex-col gap-1">
                  {extraSourcePaths.map((path) => (
                    <div key={path} className="flex min-w-0 items-center gap-1">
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
                  <span className="text-[11px] text-white/50 tabular-nums">
                    Разных входов: {extraSourcePaths.length + 1} · фото по очереди
                  </span>
                </div>
              ) : null}
            </div>
          ) : null}
        </div>

        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 border-t border-white/[0.08] px-6 py-4">
          <div className="flex shrink-0 flex-wrap items-center gap-2">
            <div className="flex items-center gap-2">
              <div className="px-1">
                <StudioKnob
                  label="Воркеры"
                  value={previewWorkerCount}
                  min={1}
                  max={
                    templateMode ? MAX_TEMPLATE_WORKERS : templateMacroMode ? 2 : MAX_MEITU_WORKERS
                  }
                  step={1}
                  disabled={controlsDisabled}
                  inline={{
                    icon: (
                      <WorkerIcon
                        size={16}
                        strokeWidth={1.5}
                        color={workerAnimal.color}
                        aria-hidden="true"
                      />
                    ),
                    text: String(previewWorkerCount),
                    title: "Воркеры: тяните вверх или вниз",
                  }}
                  onChange={
                    templateMode
                      ? setTemplateWorkers
                      : templateMacroMode
                        ? setTemplateMacroWorkers
                        : setScenarioWorkers
                  }
                />
              </div>
            </div>
            <div className="flex items-center gap-2">
              <div className="px-1">
                <StudioKnob
                  label="Фото"
                  value={photoCount}
                  min={1}
                  max={100}
                  step={1}
                  disabled={controlsDisabled}
                  inline={{
                    icon: (
                      <Images
                        size={16}
                        strokeWidth={1.5}
                        color={STUDIO_ACCENTS.sky}
                        aria-hidden="true"
                      />
                    ),
                    text: String(photoCount),
                    title: "Фото: тяните вверх или вниз",
                  }}
                  onChange={setPhotoCount}
                />
              </div>
            </div>
          </div>

          <div className="flex min-w-0 flex-1 basis-36 items-center gap-1">
            <p
              className="min-w-0 truncate text-xs text-white/60 tabular-nums"
              role="status"
              title={statusText}
            >
              {statusText}
            </p>
            <div className="shrink-0">
              <StudioIconButton
                icon={copyStatus === "Скопировано" ? Check : Copy}
                label={fullReport ? "Копировать отчёт" : "Копировать статус"}
                variant="ghost"
                disabled={!copyText}
                onClick={() => copyReport(copyText)}
              />
            </div>
            <span className="sr-only" role="status">
              {copyStatus}
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-2 @xl:ml-auto">
            <div className="shrink-0">
              <StudioButton
                label="Отмена"
                icon={Square}
                variant="destructive"
                disabled={!running}
                onClick={cancel}
              />
            </div>
            {templateMode && (
              <div className="shrink-0">
                <StudioButton
                  label="Только найти"
                  variant="secondary"
                  disabled={!canStart}
                  onClick={() => start()}
                />
              </div>
            )}
            <div className="shrink-0">
              <StudioButton
                label={templateMode ? "Применить и сохранить" : "Запустить"}
                icon={Play}
                variant="primary"
                disabled={!canStart}
                onClick={() => start(templateMode)}
              />
            </div>
          </div>
        </div>
      </section>

      <section
        aria-labelledby="benchmark-worker-preview"
        className="mt-6 rounded-xl border border-white/[0.08] bg-[#171719] p-6"
      >
        <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
          <h2 id="benchmark-worker-preview" className="text-sm font-medium text-white/90">
            Превью воркеров
          </h2>
          {!templateMode ? (
            <div className="w-44 max-w-full">
              <StudioToggle
                label="Мониторинг экранов"
                checked={monitoring}
                onChange={setMonitoring}
              />
            </div>
          ) : null}
        </div>
        <div className="mt-4 grid grid-cols-[repeat(auto-fill,minmax(min(100%,11rem),1fr))] gap-3">
          {Array.from({ length: workerCount }, (_, index) => {
            const visible = index < previewWorkerCount;
            const state =
              showingRun && visible
                ? workerStates.find((item) => item.worker === index)
                : undefined;
            return (
              <div key={`${runKey}-${index}`} hidden={!visible} className="min-w-0">
                <WorkerPreview
                  index={index + 1}
                  worker={index}
                  running={visible && running}
                  monitoring={monitoring}
                  showFrame={showingRun && visible}
                  state={state}
                  registerCanvas={(canvas) => {
                    if (canvas) previewCanvases.current.set(index, canvas);
                    else previewCanvases.current.delete(index);
                  }}
                  onEnlarge={() => {
                    if (showingRun) setEnlargedWorker(index);
                  }}
                />
              </div>
            );
          })}
        </div>
      </section>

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
  diagnosed: "Карточка найдена",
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
  showFrame,
  state,
  onEnlarge,
  registerCanvas,
}: {
  index: number;
  worker: number;
  running: boolean;
  monitoring: boolean;
  showFrame: boolean;
  state: BenchmarkWorkerState | undefined;
  onEnlarge: () => void;
  registerCanvas: (canvas: HTMLCanvasElement | null) => void;
}) {
  const { canvasRef, hasFrame } = useWorkerFramePolling(worker, running && monitoring);
  const visibleFrame = showFrame && hasFrame;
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
          className={`h-full w-full object-contain ${visibleFrame ? "" : "hidden"}`}
        />
        {running && monitoring && visibleFrame && state?.stage === "running" && (
          <WorkerPlayback key={state.job} state={state} />
        )}
        {!visibleFrame ? (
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
            {workerStageLabel(state)}
          </span>
        ) : null}
      </div>
      {state ? (
        <div className="flex min-w-0 flex-col gap-0.5 px-1 text-[11px] text-white/60">
          <span className="tabular-nums">
            Фото {state.job ?? "—"} · завершено {state.completedPhotos}
          </span>
          <span className="truncate tabular-nums">
            {state.stage === "running" && !state.templatePhase && state.actionName
              ? `Действие ${state.actionIndex}/${state.actionTotal}: ${state.actionName}`
              : workerStageLabel(state)}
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
