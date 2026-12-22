import type { MeituMacroStep, MeituPhotoPrefetch, PrefetchPhotoRequest } from "@shared/lib/tauri";

export function prefetchJobs(
  queueId: string,
  sources: readonly Omit<PrefetchPhotoRequest, "queueId" | "jobId">[]
): PrefetchPhotoRequest[] {
  return sources.map((source, index) => ({ ...source, queueId, jobId: index + 1 }));
}

export function nextPrefetchJob(
  jobs: readonly PrefetchPhotoRequest[],
  currentIndex: number,
  cancelled: boolean
): PrefetchPhotoRequest | undefined {
  return cancelled ? undefined : jobs[currentIndex + 1];
}

/**
 * Project macros have no native template IDs. Only an unambiguous documented
 * result-wait tap qualifies; it remains a replay step, not a native probe.
 */
export function uniquePrefetchResultStep(
  scenarios: readonly { steps: readonly MeituMacroStep[] }[]
): { scenario: number; step: number } | undefined {
  let selected: { scenario: number; step: number } | undefined;
  for (const [scenario, macro] of scenarios.entries()) {
    for (const [step, action] of macro.steps.entries()) {
      if (action.wait?.mode !== "result") continue;
      const region = action.wait.region;
      if (
        selected ||
        step === 0 ||
        action.type === "swipe" ||
        !region ||
        !(
          region.width > 0 &&
          region.height > 0 &&
          region.x >= 0 &&
          region.y >= 0 &&
          region.x + region.width <= 1 &&
          region.y + region.height <= 1
        )
      ) {
        return undefined;
      }
      selected = { scenario, step };
    }
  }
  return selected;
}

export function prefetchLog(report: MeituPhotoPrefetch): string {
  return [
    `[prefetch] job_id=${report.jobId}`,
    `preparation_started=${report.preparationStarted}`,
    `preparation_completed=${report.preparationCompleted}`,
    `preparation_ms=${report.preparationMs}`,
    `overlap_ms=${report.overlapMs}`,
    `wait_for_prepared_ms=${report.waitForPreparedMs}`,
    `reused_prepared=${report.reusedPrepared}`,
    `fallback_reason=${JSON.stringify(report.fallbackReason)}`,
    `invalidated=${report.invalidated}`,
  ].join(" ");
}

export function prefetchSummary(
  reports: readonly MeituPhotoPrefetch[],
  opened: readonly MeituPhotoPrefetch[] = reports
) {
  const prepared = reports.filter((report) => report.preparationCompleted);
  const waited = opened.filter((report) => report.preparationStarted);
  const average = (sum: number, count: number) => (count ? Math.round(sum / count) : 0);
  return {
    prepared: new Set(prepared.map((report) => report.jobId)).size,
    reused: new Set(reports.filter((report) => report.reusedPrepared).map((report) => report.jobId))
      .size,
    preparationMs: average(
      prepared.reduce((sum, report) => sum + report.preparationMs, 0),
      prepared.length
    ),
    waitMs: average(
      waited.reduce((sum, report) => sum + report.waitForPreparedMs, 0),
      waited.length
    ),
    // Rust measures the time intersection, not the sum of open + apply.
    overlapMs: reports.reduce((sum, report) => sum + report.overlapMs, 0),
    fallbacks: opened.filter((report) => report.fallbackReason != null).length,
    errors: reports.filter((report) => report.preparationFailed).length,
  };
}
