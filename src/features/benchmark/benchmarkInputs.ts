// Pure benchmark input assignment: which source image each queued job opens.
// Kept free of Tauri/store imports so it can be tested with plain node asserts.

export interface BenchmarkInputSummary {
  distinct: number;
  perSource: { source: string; jobs: number[] }[];
}

export interface BenchmarkSourceInput {
  source: string;
  jobs: number[];
}

export const MAX_TEMPLATE_WORKERS = 3;

export function validTemplateBatch(
  apply: boolean,
  workers: number,
  photos: number,
  sources: number
): boolean {
  return (
    Number.isInteger(workers) &&
    workers >= 1 &&
    workers <= (apply ? MAX_TEMPLATE_WORKERS : 1) &&
    sources === 1 &&
    Number.isInteger(photos) &&
    photos >= 1 &&
    photos <= (apply ? 100 : 1)
  );
}

// The bundled macro reference always participates; extra photos must be
// distinct from it and from each other. Order is stable: reference first,
// then extras in selection order.
export function resolveBenchmarkInputs(referencePath: string, extraPaths: string[]): string[] {
  const inputs = [referencePath];
  const seen = new Set(inputs);
  for (const path of extraPaths) {
    if (!seen.has(path)) {
      seen.add(path);
      inputs.push(path);
    }
  }
  return inputs;
}

// Job n opens inputs[n % inputs.length]: distinct images cycle across jobs,
// and with one input every job opens the same reference (single-reference mode).
export function sourceForJob(inputs: string[], job: number): string {
  return inputs[((job % inputs.length) + inputs.length) % inputs.length];
}

// Full job→source mapping for the report: actual distinct input count and,
// per source, which jobs (1-based) opened it.
export function summarizeInputAssignment(
  inputs: string[],
  totalPhotos: number
): BenchmarkInputSummary {
  const jobsBySource = new Map<string, number[]>();
  for (let job = 0; job < totalPhotos; job++) {
    const source = sourceForJob(inputs, job);
    const jobs = jobsBySource.get(source) ?? [];
    jobs.push(job + 1);
    jobsBySource.set(source, jobs);
  }
  return {
    distinct: jobsBySource.size,
    perSource: Array.from(jobsBySource, ([source, jobs]) => ({ source, jobs })),
  };
}
