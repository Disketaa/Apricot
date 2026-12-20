import { openProjectPhotoInMeitu, recoverMeituProjectOpen } from "@shared/lib/tauri";

import { openWithRecovery } from "./workerQueue";

export async function openProjectPhotoWithRecovery(
  path: string,
  worker: number,
  warm: boolean,
  signal: AbortSignal,
  recovered: (reason: string, detail: string) => void
) {
  return openWithRecovery(
    () => openProjectPhotoInMeitu(path, worker),
    () => recoverMeituProjectOpen(worker),
    (reason) =>
      warm &&
      !reason.includes("Meitu Android runtime lost:") &&
      !reason.includes("unconfirmed export remains"),
    () => signal.aborted,
    recovered
  );
}
