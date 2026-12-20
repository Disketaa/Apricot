// Pure classification of benchmark/project job failures. Kept free of Tauri
// and store imports so it can be tested with plain node asserts.

export interface ExportJobFailure {
  // The photo is reclassified as failed. A stored host output is never
  // reclassified: it is already counted as a success exactly once.
  countedFailed: boolean;
  // Export-stage accounting (failedExports).
  failedExport: boolean;
  // Android cleanup/confirmation is still owed for a stored output.
  pendingCleanup: boolean;
  // The worker must stop pulling jobs: a failure always blocks it, and a
  // stored-but-unconfirmed editor must not be replayed over by the next job.
  blocksWorker: boolean;
}

// stage uses the runBenchmark active-stage labels; "export" covers both the
// Android save and the host store, "export confirmation" the cleanup call.
export function classifyExportJobFailure(
  stage: string,
  hostStored: boolean,
  aborted: boolean
): ExportJobFailure {
  if (hostStored) {
    return {
      countedFailed: false,
      failedExport: false,
      pendingCleanup: true,
      blocksWorker: true,
    };
  }
  return {
    countedFailed: !aborted,
    failedExport: stage === "export",
    pendingCleanup: false,
    blocksWorker: true,
  };
}
