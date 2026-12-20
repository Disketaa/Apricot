import type { ReplayStepProgress } from "@shared/lib/tauri";

interface Preview {
  inputs: { index: number; key: string }[];
  regions: { index: number; retry: number; stableMs: number | null; completed: boolean }[];
}

export const emptyPreview: Preview = { inputs: [], regions: [] };

// Keep overlapping gestures alive until their own CSS animation ends.
export function updatePreview(state: Preview, event: ReplayStepProgress): Preview {
  const { index, inputAttempt, frameWaitMs, completed, stableMs } = event;
  if (inputAttempt !== null) {
    return {
      inputs: [...state.inputs, { index, key: `${index}-${inputAttempt}` }],
      regions: state.regions.map((region) =>
        region.index === index ? { ...region, retry: inputAttempt - 1 } : region
      ),
    };
  }
  if (frameWaitMs === null) return state;
  const current = state.regions.find((region) => region.index === index);
  // Fixed delays also emit a completion event, but never start observation.
  if (!current && completed) return state;
  const region = { index, retry: current?.retry ?? 0, stableMs, completed };
  return { ...state, regions: [...state.regions.filter((item) => item.index !== index), region] };
}
