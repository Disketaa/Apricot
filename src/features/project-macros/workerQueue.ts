// Only the final display phase admits a worker. Diagnostics also contain IDs.
export function preparedProjectWorkers(requested: number[], messages: string[]) {
  const ready = new Set<number>();
  for (const message of messages) {
    const match = /^worker_id=(\d+) user_id=\d+ display_id=\d+ created=(?:true|false)$/.exec(
      message
    );
    if (match) ready.add(Number(match[1]));
  }
  return requested.filter((worker) => ready.has(worker));
}

export function createWorkerQueue(total: number, shouldStop: () => boolean) {
  let next = 0;
  return async (worker: number, process: (worker: number, job: number) => Promise<boolean>) => {
    while (!shouldStop() && next < total) {
      const job = next++;
      if (!(await process(worker, job))) break;
    }
  };
}

function errorWithCause(message: string, cause: unknown): Error {
  return Object.assign(new Error(message), { cause });
}

export async function runQueuedWorker(
  worker: number,
  queue: (
    worker: number,
    process: (worker: number, job: number) => Promise<boolean>
  ) => Promise<void>,
  process: (worker: number, job: number) => Promise<boolean>
): Promise<void> {
  await queue(worker, process);
}

export async function openWithRecovery<T>(
  open: () => Promise<T>,
  recover: () => Promise<string>,
  shouldRecover: (reason: string) => boolean,
  cancelled: () => boolean,
  onRecovered: (reason: string, detail: string) => void
): Promise<T> {
  try {
    return await open();
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    if (!shouldRecover(reason) || cancelled()) throw error;
    let detail: string;
    try {
      detail = await recover();
    } catch (recoveryError) {
      throw errorWithCause(
        `Warm opening: ${reason}; recovery: ${String(recoveryError)}`,
        recoveryError
      );
    }
    onRecovered(reason, detail);
    if (cancelled()) throw errorWithCause("Открытие отменено после восстановления Meitu", error);
    return open();
  }
}

export type WorkerRecoveryResult<T> =
  | { status: "success"; value: T }
  | {
      status: "failed";
      photoError: unknown;
      error: unknown;
      workerRetired: boolean;
    }
  | { status: "cancelled" };

/**
 * Runs one photo attempt and, for a recoverable pre-export failure, one cold
 * restart followed by a retry from the beginning. A failed retry is reported
 * as a failed photo; `recover(true)` restores the worker for the next queued
 * photo without retrying that photo again. Export and runtime failures are
 * rejected by `shouldRecover` and are never retried here.
 */
export async function runWithWorkerRecovery<T>(
  attempt: () => Promise<T>,
  recover: (resetRecovery: boolean) => Promise<unknown>,
  shouldRecover: (error: unknown) => boolean,
  cancelled: () => boolean
): Promise<WorkerRecoveryResult<T>> {
  if (cancelled()) return { status: "cancelled" };
  try {
    const value = await attempt();
    return cancelled() ? { status: "cancelled" } : { status: "success", value };
  } catch (error) {
    if (cancelled()) return { status: "cancelled" };
    if (!shouldRecover(error)) {
      return { status: "failed", photoError: error, error, workerRetired: true };
    }
    try {
      await recover(false);
    } catch (recoveryError) {
      return {
        status: "failed",
        photoError: error,
        error: recoveryError,
        workerRetired: true,
      };
    }
    if (cancelled()) return { status: "cancelled" };
  }

  try {
    const value = await attempt();
    return cancelled() ? { status: "cancelled" } : { status: "success", value };
  } catch (retryError) {
    if (cancelled()) return { status: "cancelled" };
    if (!shouldRecover(retryError)) {
      return {
        status: "failed",
        photoError: retryError,
        error: retryError,
        workerRetired: true,
      };
    }
    try {
      await recover(true);
    } catch (recoveryError) {
      return {
        status: "failed",
        photoError: retryError,
        error: recoveryError,
        workerRetired: true,
      };
    }
    if (cancelled()) return { status: "cancelled" };
    return {
      status: "failed",
      photoError: retryError,
      error: retryError,
      workerRetired: false,
    };
  }
}
