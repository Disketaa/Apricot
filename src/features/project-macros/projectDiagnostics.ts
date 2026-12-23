export interface DiagnosticSnapshot {
  runId: string;
  startedAtMs: number;
  revision: number;
  report: string;
}

type Persist = (snapshot: DiagnosticSnapshot) => Promise<void>;
const LIMIT = 16 * 1024;
const MAX_EVENTS = 24;
const utf8 = new TextEncoder();

// Never persist paths, URLs, credentials, source names or arbitrary console dumps.
export function redactDiagnostic(value: string) {
  return value
    .slice(0, 4096)
    .replace(/(?:https?:\/\/|content:\/\/|file:\/\/)[^\s"'<>]+/gi, "[url]")
    .replace(
      /(?:\\\\\?\\)?(?:[A-Z]:[\\/]|\\\\|\/(?:sdcard|storage|data|mnt|tmp)\/)[^"'<>;|\r\n]*?(?=$|["'<>;|\r\n]|:\s)/gi,
      "[path]"
    )
    .replace(/\b(?:bearer|basic)\s+[\w.+/=-]+/gi, "[credential]")
    .replace(
      /\b(?:access[_-]?token|refresh[_-]?token|token|password|secret|authorization|cookie|api[_-]?key)\b\s*[:=]\s*["']?[^,\s;"']+/gi,
      "[credential]"
    )
    .replace(/\b[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}\b/gi, "[email]")
    .replace(/[A-Za-z0-9_=-]{32,}/g, "[redacted]")
    .replace(/\p{Cc}+/gu, " ")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 320);
}

export function createDiagnostics(
  runId: string,
  build: string,
  mode: "templates" | "scenarios",
  count: number,
  total: number,
  persist?: Persist,
  startedAtMs = Date.now()
) {
  const workers = Array.from({ length: count }, () => ({
    preparation: "not_started",
    stage: "pending",
    job: 0,
    exported: 0,
    saved: 0,
    confirmed: 0,
    failed: 0,
    recovery: 0,
    recoveryFailed: 0,
  }));
  const events: string[] = [];
  let omitted = 0;
  let first = "";
  let terminal = "";
  let finalization = "";
  let summary = "Running";
  const skippedEffectJobs: string[] = [];
  let skippedEffectChars = 0;
  let skippedEffectOmitted = 0;
  let revision = 0;
  let pending: DiagnosticSnapshot | undefined;
  let writing = false;
  let persistedRevision = 0;
  const drained = new Set<() => void>();

  function report() {
    const essential = [
      "Apricot Projects run=" + runId + " build=" + redactDiagnostic(build) + " mode=" + mode,
      "Started=" + new Date(startedAtMs).toISOString() + " photos=" + total,
      ...workers.map(
        (w, id) =>
          "worker_id=" +
          id +
          " job=" +
          w.job +
          " stage=" +
          w.stage +
          " preparation=" +
          w.preparation +
          " completed=" +
          w.saved +
          " failed=" +
          w.failed +
          " recovery_ok=" +
          w.recovery +
          " recovery_failed=" +
          w.recoveryFailed +
          " exported=" +
          w.exported +
          " confirmed=" +
          w.confirmed +
          " unconfirmed=" +
          (w.exported - w.confirmed)
      ),
      ...(first ? ["First error: " + first] : []),
      ...(terminal ? ["Processing stopped: " + terminal] : []),
      ...(skippedEffectJobs.length
        ? [
            "Skipped unverified effects: jobs=" +
              skippedEffectJobs.join(",") +
              (skippedEffectOmitted ? " omitted=" + skippedEffectOmitted : ""),
          ]
        : []),
      ...(finalization ? ["Finalization error: " + finalization] : []),
      summary,
    ];
    const selected = events.slice();
    while (
      selected.length &&
      utf8.encode([...essential, ...selected].join("\n")).length > LIMIT - 128
    )
      selected.shift();
    return [
      ...essential,
      ...selected,
      ...(omitted + events.length - selected.length
        ? ["Earlier events omitted: " + (omitted + events.length - selected.length)]
        : []),
    ].join("\n");
  }

  async function drain() {
    if (!persist || writing) return;
    writing = true;
    try {
      while (pending) {
        const snapshot = pending;
        pending = undefined;
        try {
          await persist(snapshot);
          persistedRevision = snapshot.revision;
        } catch {
          // The previous disk snapshot remains intact. Retry with the next
          // meaningful event, without altering the photo queue outcome.
        }
      }
    } finally {
      writing = false;
      for (const complete of drained) complete();
    }
  }

  function checkpoint() {
    if (!persist) return;
    pending = { runId, startedAtMs, revision: ++revision, report: report() };
    void drain();
  }

  function note(message: string) {
    if (events.length === MAX_EVENTS) {
      events.shift();
      omitted++;
    }
    events.push(new Date().toISOString() + " " + redactDiagnostic(message));
    checkpoint();
  }

  function flush(timeoutMs: number) {
    if (!persist || persistedRevision === revision) return Promise.resolve(true);
    if (!writing) return Promise.resolve(false);
    return new Promise<boolean>((resolve) => {
      const complete = () => {
        clearTimeout(timeout);
        drained.delete(complete);
        resolve(persistedRevision === revision);
      };
      const timeout = setTimeout(complete, timeoutMs);
      drained.add(complete);
    });
  }

  const batch = {
    flush,
    workers,
    checkpoint,
    note,
    stage(worker: number, job: number, stage: string) {
      Object.assign(workers[worker], { job, stage });
      checkpoint();
    },
    failure(
      stage: string,
      error: string,
      kind: "attempt" | "stopped" | "finalization" = "attempt"
    ) {
      const entry = redactDiagnostic(stage + ": " + error);
      if (!first) first = entry;
      if (kind === "stopped") terminal = entry;
      if (kind === "finalization") finalization = entry;
      note("error " + entry);
    },
    skippedEffect(job: number, photoId: string) {
      const entry = /^\d{1,24}$/.test(photoId) ? `${job}:${photoId}` : String(job);
      const length = entry.length + 1;
      if (skippedEffectChars + length > 4096) skippedEffectOmitted++;
      else {
        skippedEffectJobs.push(entry);
        skippedEffectChars += length;
      }
      checkpoint();
    },
    finish(saved: number, errors: number, cancelled: boolean, elapsed: number) {
      summary =
        (cancelled ? "Cancelled" : "Finished") +
        ": saved=" +
        saved +
        "/" +
        total +
        " errors=" +
        errors +
        " duration_ms=" +
        Math.round(elapsed);
      checkpoint();
    },
    report,
  };
  return batch;
}

let latest: ReturnType<typeof createDiagnostics> | undefined;
const listeners = new Set<() => void>();

export function startDiagnostics(
  runId: string,
  mode: "templates" | "scenarios",
  workers: number,
  photos: number,
  persist: Persist
) {
  latest = createDiagnostics(
    runId,
    import.meta.env?.VITE_APRICOT_COMMIT ?? "unknown",
    mode,
    workers,
    photos,
    persist
  );
  latest.checkpoint();
  for (const listener of listeners) listener();
  return latest;
}

export const latestDiagnostics = () => latest;

export function subscribeDiagnostics(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
