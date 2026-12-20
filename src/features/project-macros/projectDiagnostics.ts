export function createDiagnostics(
  commit: string,
  scenarios: string[],
  count: number,
  total: number
) {
  const workers = Array.from({ length: count }, () => ({
    preparation: "not_started",
    scenario: "",
    exported: 0,
    saved: 0,
    confirmed: 0,
    failed: 0,
    recovery: 0,
    recoveryFailed: 0,
  }));
  const details: string[] = [];
  let omitted = 0;
  let summary = "Running";
  const note = (line: string) => {
    if (details.length < 24) details.push(line.replace(/\s+/g, " ").slice(0, 600));
    else omitted++;
  };
  const outcomes: string[] = [];
  return {
    workers,
    note,
    outcomes,
    finish(saved: number, errors: number, cancelled: boolean, elapsed: number) {
      summary = `${cancelled ? "Cancelled" : "Finished"}: saved=${saved}/${total} errors=${errors} duration_ms=${Math.round(elapsed)}`;
    },
    report() {
      return [
        `Apricot commit=${commit} scenario=${scenarios.join(" → ")} workers=${count} photos=${total}`,
        ...workers.map(
          (w, id) =>
            `worker_id=${id} preparation=${w.preparation} completed=${w.saved} failed=${w.failed} recovery_ok=${w.recovery} recovery_failed=${w.recoveryFailed} exported=${w.exported} confirmed=${w.confirmed} journal_cleanup_deferred=${w.confirmed} unconfirmed=${w.exported - w.confirmed}`
        ),
        ...details,
        ...(omitted ? [`Additional events omitted: ${omitted}`] : []),
        ...outcomes,
        summary,
      ].join("\n");
    },
  };
}

let latest: ReturnType<typeof createDiagnostics> | undefined;

export function startDiagnostics(scenarios: string[], workers: number, photos: number) {
  latest = createDiagnostics(import.meta.env.VITE_APRICOT_COMMIT, scenarios, workers, photos);
  return latest;
}

export const latestDiagnostics = () => latest;
