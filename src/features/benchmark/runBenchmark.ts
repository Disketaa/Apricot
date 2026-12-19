import { enabledSteps, type NamedMacro } from "@features/meitu/macroModel";
import {
  type BenchmarkTelemetry,
  cancelMeituReplay,
  confirmMeituProjectExport,
  finishMeituProjectBatch,
  MAX_MEITU_WORKERS,
  type MeituMacroStep,
  openProjectPhotoInMeitu,
  prepareMeituProjectBatch,
  replayMeituMacro,
  saveMeituPhoto,
  startBenchmarkTelemetry,
  stopBenchmarkTelemetry,
  storeBenchmarkExport,
} from "@shared/lib/tauri";

import { useEditorStore } from "@/store/useEditorStore";

export interface BenchmarkRunResult {
  workers: number;
  completed: number;
  failures: string[];
  cancelled: boolean;
  resultPaths: string[];
}

export type BenchmarkWorkerStage =
  | "preparing"
  | "opening"
  | "ready"
  | "running"
  | "exporting"
  | "completed"
  | "failed"
  | "cancelled";

export interface BenchmarkWorkerState {
  runId: string;
  worker: number;
  stage: BenchmarkWorkerStage;
  actionIndex: number;
  actionTotal: number;
  actionType: string;
  actionName: string;
  startedAt: number | null;
  finishedAt: number | null;
  error: string | null;
  resultPath: string | null;
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function actionLabel(step: MeituMacroStep): { type: string; name: string } {
  return step.type === "swipe"
    ? {
        type: "swipe",
        name: `Свайп (${Math.round(step.x * 100) / 100}, ${Math.round(step.y * 100) / 100}) → (${Math.round((step.x2 ?? 0) * 100) / 100}, ${Math.round((step.y2 ?? 0) * 100) / 100})`,
      }
    : {
        type: "tap",
        name: `Тап (${Math.round(step.x * 100) / 100}, ${Math.round(step.y * 100) / 100})`,
      };
}

export async function runBenchmark(
  scenario: NamedMacro,
  referencePath: string,
  workerCount: number,
  signal: AbortSignal,
  reportActiveWorkers: (count: number) => void,
  reportWorkerStates?: (states: BenchmarkWorkerState[]) => void,
  monitoring = true,
  reportTelemetry?: (telemetry: BenchmarkTelemetry | null) => void
): Promise<BenchmarkRunResult> {
  const { isProcessing, isUpdatingPhotos, setProcessing, addLog } = useEditorStore.getState();
  if (isProcessing || isUpdatingPhotos) {
    throw new Error("Сейчас нельзя запустить замер: идёт обработка или запись сценария.");
  }
  const steps = enabledSteps(scenario);
  if (!steps.length || steps.length > 200) {
    throw new Error(`«${scenario.name}»: нужно от 1 до 200 включённых действий.`);
  }
  if (!scenario.width || !scenario.height) {
    throw new Error(`«${scenario.name}»: запишите сценарий в редакторе.`);
  }
  const workerLimit = Math.min(Math.max(1, Math.floor(workerCount) || 1), MAX_MEITU_WORKERS);
  const runId = `run-${Date.now().toString(36)}`;
  const snapshot = { steps, width: scenario.width, height: scenario.height };
  const startedWorkers: number[] = [];
  const failures: string[] = [];
  const resultPaths: string[] = [];
  let completed = 0;
  let activeWorkers = 0;

  // Per-worker state keyed by run ID + worker ID. Every patch merges into the
  // worker's own record, so one worker's progress never overwrites another's.
  const workerStates = new Map<number, BenchmarkWorkerState>();
  const reportWorkers = () => reportWorkerStates?.([...workerStates.values()]);
  const setWorkerState = (worker: number, patch: Partial<BenchmarkWorkerState>): void => {
    const current = workerStates.get(worker) ?? {
      runId,
      worker,
      stage: "preparing" as BenchmarkWorkerStage,
      actionIndex: 0,
      actionTotal: steps.length,
      actionType: "",
      actionName: "",
      startedAt: null,
      finishedAt: null,
      error: null,
      resultPath: null,
    };
    workerStates.set(worker, { ...current, ...patch, runId, worker });
    reportWorkers();
  };

  const onAbort = () => {
    // Pass the run ID so a cancel that lands before a worker registers its
    // replay is remembered and rejects that replay instead of being lost.
    void cancelMeituReplay({ runId }).catch((error: unknown) =>
      addLog(`Не удалось отменить воспроизведение: ${errorMessage(error)}`)
    );
  };
  signal.addEventListener("abort", onAbort);

  const setStage = (stage: string, percent: number) =>
    setProcessing(true, { stage, percent, etaSeconds: 0, determinate: percent > 0 });

  const markCancelled = (worker: number) =>
    setWorkerState(worker, { stage: "cancelled", finishedAt: Date.now() });

  try {
    // Start sampling before batch preparation; telemetry failures never fail
    // the run itself. One shared sampler covers all workers.
    try {
      reportTelemetry?.(null);
      await startBenchmarkTelemetry(workerLimit, monitoring);
    } catch (telemetryError: unknown) {
      addLog(`Телеметрия замера недоступна: ${errorMessage(telemetryError)}`);
    }
    setStage("Подготовка воркеров…", 2);
    const workerIds = Array.from({ length: workerLimit }, (_, worker) => worker);
    if (signal.aborted) {
      workerIds.forEach(markCancelled);
      return {
        workers: workerLimit,
        completed,
        failures,
        cancelled: true,
        resultPaths,
      };
    }
    workerIds.forEach((worker) =>
      setWorkerState(worker, { stage: "preparing", startedAt: Date.now() })
    );
    let preparedWorkers: number[] = [];
    try {
      const preparation = await prepareMeituProjectBatch(workerIds);
      preparation.forEach(addLog);
      preparedWorkers = workerIds;
      startedWorkers.push(...preparedWorkers);
    } catch (error) {
      failures.push(`Не запустился обработчик: ${errorMessage(error)}`);
      workerIds.forEach((worker) =>
        setWorkerState(worker, {
          stage: "failed",
          finishedAt: Date.now(),
          error: errorMessage(error),
        })
      );
    }
    if (signal.aborted) {
      preparedWorkers.forEach(markCancelled);
      return {
        workers: workerLimit,
        completed,
        failures,
        cancelled: true,
        resultPaths,
      };
    }

    // Independent per-worker pipelines: each worker opens its photo, waits
    // only for its own editor readiness, then replays and exports. No global
    // opened/ready barrier — a ready worker starts replaying immediately.
    setStage(`Выполнение сценария: воркеров ${preparedWorkers.length}…`, 40);

    const runWorker = async (worker: number): Promise<void> => {
      reportActiveWorkers(++activeWorkers);
      try {
        if (signal.aborted) {
          markCancelled(worker);
          return;
        }
        setWorkerState(worker, { stage: "opening" });
        const opened = await openProjectPhotoInMeitu(referencePath, worker);
        opened.logs.forEach(addLog);
        if (signal.aborted) {
          markCancelled(worker);
          return;
        }
        setWorkerState(worker, { stage: "ready" });
        setWorkerState(worker, { stage: "running", startedAt: Date.now(), actionIndex: 0 });
        await replayMeituMacro(snapshot.steps, snapshot.width, snapshot.height, {
          projectWorker: worker,
          runId,
          onStep: (progress) => {
            // Ignore stale events from a previous run or another worker.
            if (progress.runId !== runId || progress.projectWorker !== worker) return;
            const step = snapshot.steps[progress.index];
            if (!step) return;
            const label = actionLabel(step);
            setWorkerState(worker, {
              stage: "running",
              actionIndex: progress.index + 1,
              actionType: label.type,
              actionName: label.name,
            });
          },
        });
        if (signal.aborted) {
          markCancelled(worker);
          return;
        }
        setWorkerState(worker, { stage: "exporting" });
        const exported = await saveMeituPhoto(true, worker);
        exported.logs.forEach(addLog);
        if (!exported.processedPath) throw new Error("Meitu не вернула сохранённое фото.");
        // Once export produced a photo, always finish storing and confirming
        // it, even if cancellation arrives: a stored export must never be
        // discarded or left unconfirmed on the Android side.
        const stored = await storeBenchmarkExport(exported.processedPath, runId, worker);
        resultPaths.push(stored);
        completed++;
        setWorkerState(worker, {
          stage: "completed",
          finishedAt: Date.now(),
          resultPath: stored,
          error: null,
        });
        try {
          await confirmMeituProjectExport(worker);
        } catch (confirmError: unknown) {
          addLog(
            `Воркер ${worker + 1}: подтверждение экспорта не удалось: ${errorMessage(confirmError)}`
          );
        }
      } catch (error) {
        failures.push(`Воркер ${worker + 1}: ${errorMessage(error)}`);
        setWorkerState(worker, {
          stage: signal.aborted ? "cancelled" : "failed",
          finishedAt: Date.now(),
          error: errorMessage(error),
        });
      } finally {
        reportActiveWorkers(--activeWorkers);
      }
    };
    // Wait for every started worker task to settle before shared cleanup runs.
    await Promise.all(preparedWorkers.map(runWorker));
    if (signal.aborted) {
      for (const worker of preparedWorkers) {
        const state = workerStates.get(worker);
        if (state && !["completed", "failed", "cancelled"].includes(state.stage))
          markCancelled(worker);
      }
    }
  } finally {
    signal.removeEventListener("abort", onAbort);
    for (const worker of startedWorkers.reverse()) {
      try {
        addLog(`Обработчик ${worker + 1} завершён: ${await finishMeituProjectBatch(worker)}`);
      } catch (error) {
        failures.push(`Не удалось завершить сессию Meitu: ${errorMessage(error)}`);
      }
    }
    setProcessing(false);
    // Stop sampling after final cleanup, including cancellation and failures.
    try {
      const summary = await stopBenchmarkTelemetry(completed);
      reportTelemetry?.(summary);
      addLog(
        `Телеметрия: ${summary.elapsedSeconds.toFixed(0)} с, ` +
          `${summary.completedExports} фото, ${summary.photosPerMinute.toFixed(1)} фото/мин, ` +
          `CPU система ${summary.totalCpuAvg.toFixed(0)}% (пик ${summary.totalCpuPeak.toFixed(0)}%), ` +
          `WSA ${summary.wsaCpuAvg.toFixed(0)}% (пик ${summary.wsaCpuPeak.toFixed(0)}%), ` +
          `Apricot ${summary.apricotCpuAvg.toFixed(0)}% (пик ${summary.apricotCpuPeak.toFixed(0)}%), ` +
          `WSA ОЗУ ${summary.wsaMemoryAvgMb.toFixed(0)} МБ (пик ${summary.wsaMemoryPeakMb.toFixed(0)} МБ)`
      );
    } catch {
      // Telemetry was never started or already stopped: nothing to summarize.
    }
  }
  return {
    workers: workerLimit,
    completed,
    failures,
    cancelled: signal.aborted,
    resultPaths,
  };
}
