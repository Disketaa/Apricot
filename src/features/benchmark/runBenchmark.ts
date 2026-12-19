import { enabledSteps, type NamedMacro } from "@features/meitu/macroModel";
import {
  cancelMeituReplay,
  confirmMeituProjectExport,
  finishMeituProjectBatch,
  MAX_MEITU_WORKERS,
  type MeituProcessResult,
  openProjectPhotoInMeitu,
  prepareMeituProjectBatch,
  replayMeituMacro,
  saveMeituPhoto,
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

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export async function runBenchmark(
  scenario: NamedMacro,
  referencePath: string,
  workerCount: number,
  signal: AbortSignal,
  reportActiveWorkers: (count: number) => void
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

  const onAbort = () => {
    void cancelMeituReplay().catch((error: unknown) =>
      addLog(`Не удалось отменить воспроизведение: ${errorMessage(error)}`)
    );
  };
  signal.addEventListener("abort", onAbort);

  const setStage = (stage: string, percent: number) =>
    setProcessing(true, { stage, percent, etaSeconds: 0, determinate: percent > 0 });

  try {
    setStage("Подготовка воркеров…", 2);
    const workerIds = Array.from({ length: workerLimit }, (_, worker) => worker);
    let preparedWorkers: number[] = [];
    try {
      const preparation = await prepareMeituProjectBatch(workerIds);
      preparation.forEach(addLog);
      preparedWorkers = workerIds;
      startedWorkers.push(...preparedWorkers);
    } catch (error) {
      failures.push(`Не запустился обработчик: ${errorMessage(error)}`);
    }

    // Open the same reference photo in every worker sequentially; each open
    // returns only after the editor.ready barrier, so no replay starts early.
    const opened = new Map<number, MeituProcessResult>();
    for (const worker of preparedWorkers) {
      if (signal.aborted) break;
      try {
        const result = await openProjectPhotoInMeitu(referencePath, worker);
        result.logs.forEach(addLog);
        opened.set(worker, result);
      } catch (error) {
        failures.push(`Воркер ${worker + 1}: ${errorMessage(error)}`);
      }
    }
    const readyWorkers = preparedWorkers.filter((worker) => opened.has(worker));

    const runWorker = async (worker: number): Promise<void> => {
      reportActiveWorkers(++activeWorkers);
      try {
        if (signal.aborted) return;
        setStage(`Воркер ${worker + 1}: воспроизведение…`, 40);
        await replayMeituMacro(snapshot.steps, snapshot.width, snapshot.height, {
          projectWorker: worker,
        });
        if (signal.aborted) return;
        setStage(`Воркер ${worker + 1}: сохранение результата…`, 80);
        const exported = await saveMeituPhoto(true, worker);
        exported.logs.forEach(addLog);
        if (!exported.processedPath) throw new Error("Meitu не вернула сохранённое фото.");
        const stored = await storeBenchmarkExport(exported.processedPath, runId, worker);
        resultPaths.push(stored);
        await confirmMeituProjectExport(worker);
        completed++;
      } catch (error) {
        failures.push(`Воркер ${worker + 1}: ${errorMessage(error)}`);
      } finally {
        reportActiveWorkers(--activeWorkers);
      }
    };
    await Promise.all(readyWorkers.map(runWorker));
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
  }
  return {
    workers: workerLimit,
    completed,
    failures,
    cancelled: signal.aborted,
    resultPaths,
  };
}
