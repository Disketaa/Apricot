import { type BenchmarkRunResult,runBenchmark } from "@features/benchmark/runBenchmark";
import { MACRO_ICONS, resolveMacroAppearance } from "@features/macro-appearance/macroAppearance";
import { loadMacros } from "@features/meitu/macroModel";
import { getMacroReferencePhoto, MAX_MEITU_WORKERS } from "@shared/lib/tauri";
import { studioAccentStyle } from "@shared/tokens/studioAccent";
import { StudioButton, StudioSection, StudioSlider } from "@shared/ui";
import { convertFileSrc } from "@tauri-apps/api/core";
import { ImageOff, Play, Square } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const WORKERS_STORAGE_KEY = "apricot.benchmarkWorkers";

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
  const parts = [`Завершено воркеров: ${result.completed} из ${result.workers}`];
  if (result.cancelled) parts.push("замер отменён");
  if (result.failures.length) parts.push(`ошибок: ${result.failures.length}`);
  if (result.resultPaths[0])
    parts.push(`результаты: ${referenceFileName(result.resultPaths[0])} и другие в папке запуска`);
  return parts.join(" · ");
};

export function BenchmarkWorkspace() {
  const processing = useEditorStore((state) => state.isProcessing);
  const [scenarios] = useState(loadMacros);
  const [scenarioId, setScenarioId] = useState<string | null>(null);
  const [referencePath, setReferencePath] = useState<string | null>(null);
  const [referenceError, setReferenceError] = useState("");
  const [workerCount, setWorkerCount] = useState(loadWorkerCount);
  const [running, setRunning] = useState(false);
  const [activeWorkers, setActiveWorkers] = useState(0);
  const [summary, setSummary] = useState("");
  const abortRef = useRef<AbortController | null>(null);

  const start = () => {
    const scenario = scenarios.find((item) => item.id === scenarioId);
    if (!scenario || !referencePath || abortRef.current) return;
    const controller = new AbortController();
    abortRef.current = controller;
    setRunning(true);
    setSummary("");
    setActiveWorkers(0);
    void runBenchmark(scenario, referencePath, workerCount, controller.signal, setActiveWorkers)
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

  useEffect(() => {
    if (scenarioId && !scenarios.some((scenario) => scenario.id === scenarioId))
      setScenarioId(null);
  }, [scenarios, scenarioId]);

  const canStart = Boolean(scenarioId && referencePath) && !processing && !running;
  const controlsDisabled = processing || running;
  const referenceSrc = referencePath ? convertFileSrc(referencePath) : null;

  return (
    <div className="mx-auto flex w-full max-w-4xl flex-col gap-6">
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
                ? `Замер идёт: активных воркеров ${activeWorkers} из ${workerCount}`
                : "Ожидание запуска"}
            </p>
            {summary ? (
              <p className="text-xs text-white/70" role="status">
                {summary}
              </p>
            ) : null}
          </StudioSection>
        </div>
      </div>

      <StudioSection title="Превью воркеров" defaultOpen>
        <div className="grid grid-cols-[repeat(auto-fill,minmax(96px,1fr))] gap-4">
          {Array.from({ length: workerCount }, (_, index) => (
            <WorkerPortraitPlaceholder
              key={index}
              index={index + 1}
              running={running}
              referenceSrc={referenceSrc}
            />
          ))}
        </div>
      </StudioSection>
    </div>
  );
}

function WorkerPortraitPlaceholder({
  index,
  running,
  referenceSrc,
}: {
  index: number;
  running: boolean;
  referenceSrc: string | null;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <div
        className={`relative aspect-[9/16] w-full overflow-hidden rounded-[8px] bg-[#1C1C1E] ring-1 ring-inset ${
          running ? "ring-[#FB9F3A]/60" : "ring-white/[0.08]"
        }`}
      >
        {referenceSrc ? (
          <img
            src={referenceSrc}
            alt=""
            draggable={false}
            className="h-full w-full object-cover opacity-50"
          />
        ) : (
          <div className="flex h-full w-full items-center justify-center text-white/30">
            <ImageOff size={28} strokeWidth={1.5} />
          </div>
        )}
        <span className="absolute top-2 left-2 rounded-full bg-black/60 px-2 py-0.5 text-[11px] font-medium text-white/80 tabular-nums">
          {`Воркер ${index}`}
        </span>
      </div>
    </div>
  );
}
