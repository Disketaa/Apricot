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
  queue: (worker: number, process: (worker: number, job: number) => Promise<boolean>) => Promise<void>,
  process: (worker: number, job: number) => Promise<boolean>,
  finish: (worker: number) => Promise<void>
): Promise<void> {
  try {
    await queue(worker, process);
  } finally {
    await finish(worker);
  }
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
      throw errorWithCause(`Warm opening: ${reason}; recovery: ${String(recoveryError)}`, recoveryError);
    }
    onRecovered(reason, detail);
    if (cancelled()) throw errorWithCause("Открытие отменено после восстановления Meitu", error);
    return open();
  }
}
