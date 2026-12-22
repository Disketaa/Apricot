import {
  openProjectPhotoInMeitu,
  type PrefetchPhotoRequest,
  recoverMeituProjectOpen,
  recoverMeituProjectPhoto,
} from "@shared/lib/tauri";

import { openWithRecovery } from "./workerQueue";

export async function openProjectPhotoWithRecovery(
  path: string,
  worker: number,
  warm: boolean,
  signal: AbortSignal,
  recovered: (reason: string, detail: string) => void,
  options: {
    recover?: boolean;
    benchmarkWarmObservation?: boolean;
    benchmarkColdObservation?: boolean;
    benchmarkJobId?: number;
    prefetchJob?: PrefetchPhotoRequest;
  } = {}
) {
  return openWithRecovery(
    () =>
      openProjectPhotoInMeitu(
        path,
        worker,
        options.benchmarkWarmObservation,
        options.benchmarkColdObservation,
        options.benchmarkJobId,
        options.prefetchJob
      ),
    () => recoverMeituProjectOpen(worker),
    (reason) =>
      options.recover !== false &&
      warm &&
      !reason.includes("Meitu Android runtime lost:") &&
      !reason.includes("unconfirmed export remains"),
    () => signal.aborted,
    recovered
  );
}

export function recoverProjectPhotoSession(worker: number, resetRecovery = false) {
  return recoverMeituProjectPhoto(worker, resetRecovery);
}
