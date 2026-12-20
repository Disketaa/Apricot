import type { MacroAppearance } from "@features/macro-appearance/macroAppearance";
import type { ActionWait, MeituMacroStep } from "@shared/lib/tauri";

interface MacroActionBase {
  wait?: ActionWait;
  id: string;
  name: string;
  enabled: boolean;
  x: number;
  y: number;
  delayMs: number;
  recordedAt?: number;
  timelineMs?: number;
}

export interface TapMacroAction extends MacroActionBase {
  type: "tap";
}

export interface SwipeMacroAction extends MacroActionBase {
  type: "swipe";
  x2: number;
  y2: number;
  durationMs: number;
}

export type MacroAction = TapMacroAction | SwipeMacroAction;

export interface Macro {
  initialDelayMs?: number;
  width: number;
  height: number;
  steps: MacroAction[];
}

export interface NamedMacro extends Macro {
  id: string;
  name: string;
  appearance?: MacroAppearance;
}

export const MACRO_STORAGE_KEY = "apricot:meitu-macros";

export const emptyMacro = (): Macro => ({ width: 0, height: 0, steps: [] });

export const createTapAction = (
  stepNumber: number,
  x: number,
  y: number,
  delayMs: number
): MacroAction => ({
  id: crypto.randomUUID(),
  type: "tap",
  name: `Действие ${stepNumber}`,
  enabled: true,
  x,
  y,
  delayMs,
});

export const createSwipeAction = (
  stepNumber: number,
  x: number,
  y: number,
  x2: number,
  y2: number,
  durationMs: number,
  delayMs: number
): MacroAction => ({
  id: crypto.randomUUID(),
  type: "swipe",
  name: `Действие ${stepNumber}`,
  enabled: true,
  x,
  y,
  x2,
  y2,
  durationMs,
  delayMs,
});

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const isFiniteNumber = (value: unknown): value is number =>
  typeof value === "number" && Number.isFinite(value);

const isMacroAction = (value: unknown): value is MacroAction =>
  isRecord(value) &&
  typeof value.id === "string" &&
  (value.type === "tap" ||
    (value.type === "swipe" &&
      isFiniteNumber(value.x2) &&
      isFiniteNumber(value.y2) &&
      isFiniteNumber(value.durationMs))) &&
  typeof value.name === "string" &&
  typeof value.enabled === "boolean" &&
  isFiniteNumber(value.x) &&
  isFiniteNumber(value.y) &&
  isFiniteNumber(value.delayMs);

export const isNamedMacro = (value: unknown): value is NamedMacro =>
  isRecord(value) &&
  typeof value.id === "string" &&
  typeof value.name === "string" &&
  isFiniteNumber(value.width) &&
  isFiniteNumber(value.height) &&
  Array.isArray(value.steps) &&
  value.steps.every(isMacroAction);

const resetMacros = (reason: string): NamedMacro[] => {
  console.warn(
    `[Apricot][meitu-macros] Несовместимый формат хранилища (${reason}); список сценариев сброшен.`
  );
  try {
    localStorage.setItem(MACRO_STORAGE_KEY, "[]");
  } catch {
    // Storage unavailable — treat the list as empty anyway.
  }
  return [];
};

export const loadMacros = (): NamedMacro[] => {
  let saved: string | null;
  try {
    saved = localStorage.getItem(MACRO_STORAGE_KEY);
  } catch {
    return [];
  }
  if (saved === null) return [];
  let parsed: unknown;
  try {
    parsed = JSON.parse(saved);
  } catch {
    return resetMacros("повреждённый JSON");
  }
  if (!Array.isArray(parsed) || !parsed.every(isNamedMacro)) {
    return resetMacros("ожидался NamedMacro[]");
  }
  return (parsed as NamedMacro[]).map(migrateWait);
};

export const saveMacros = (macros: NamedMacro[]): void => {
  try {
    localStorage.setItem(MACRO_STORAGE_KEY, JSON.stringify(macros));
  } catch (e) {
    console.warn("[Apricot][meitu-macros] Не удалось сохранить сценарии:", e);
  }
};

export const defaultWait = (ms = 0): ActionWait => ({
  mode: ms > 0 ? "fixed" : "immediate",
  fixedMs: ms,
  retryCount: 0,
  retryIntervalMs: 2000,
  stabilityMs: 1500,
  timeoutMs: 5000,
});
export const MAX_ADAPTIVE_TIMEOUT_MS = 60_000;
export const minTimeout = (wait: ActionWait) =>
  wait.mode === "result" ? (Math.floor(wait.stabilityMs / 1000) + 1) * 1000 : 1000;
export function limitWait(wait: ActionWait): ActionWait {
  const bounded = {
    ...wait,
    retryCount: Math.max(0, Math.min(10, Math.round(wait.retryCount ?? 0))),
    retryIntervalMs: Math.max(
      500,
      Math.min(5000, Math.round((wait.retryIntervalMs ?? 2000) / 500) * 500)
    ),
    stabilityMs: Math.max(300, Math.min(3000, Math.round(wait.stabilityMs))),
    fixedMs: Math.max(0, Math.min(30000, Math.round(wait.fixedMs))),
  };
  return {
    ...bounded,
    timeoutMs: Math.max(
      minTimeout(bounded),
      Math.min(MAX_ADAPTIVE_TIMEOUT_MS, Math.round(wait.timeoutMs))
    ),
  };
}
export function migrateWait<T extends Macro>(macro: T): T {
  if (macro.initialDelayMs !== undefined)
    return {
      ...macro,
      steps: macro.steps.map((s) => (s.wait ? { ...s, wait: limitWait(s.wait) } : s)),
    };
  const enabled = macro.steps.filter((s) => s.enabled);
  let i = 0;
  return {
    ...macro,
    initialDelayMs: enabled[0]?.delayMs ?? 0,
    steps: macro.steps.map((s) => ({
      ...s,
      delayMs: 0,
      wait: s.wait ?? defaultWait(s.enabled ? enabled[++i]?.delayMs : 0),
    })),
  };
}

export const enabledSteps = (macro: Macro): MeituMacroStep[] => {
  const { steps, initialDelayMs } = migrateWait(macro);
  return steps
    .filter((step) => step.enabled)
    .map((step, index) => ({
      x: step.x,
      y: step.y,
      type: step.type,
      delayMs: index === 0 ? (initialDelayMs ?? 0) : 0,
      wait: step.wait,
      ...(step.type === "swipe" ? { x2: step.x2, y2: step.y2, durationMs: step.durationMs } : {}),
    }));
};

export function nextWait(wait: ActionWait, ratio: number): ActionWait {
  if (wait.mode === "result") return { ...wait, mode: wait.fixedMs ? "fixed" : "immediate" };
  const width = 0.5 * Math.min(1, 1 / ratio);
  const height = width * ratio;
  return limitWait({
    ...wait,
    mode: wait.mode === "change" ? "result" : "change",
    region: wait.region ?? { x: (1 - width) / 2, y: (1 - height) / 2, width, height },
  });
}
