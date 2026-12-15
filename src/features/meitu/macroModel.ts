import type { MeituMacroStep } from "@shared/lib/tauri";

export interface MacroAction {
  id: string;
  type: "tap";
  name: string;
  enabled: boolean;
  x: number;
  y: number;
  delayMs: number;
}

export interface Macro {
  width: number;
  height: number;
  steps: MacroAction[];
}

export interface NamedMacro extends Macro {
  id: string;
  name: string;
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

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const isFiniteNumber = (value: unknown): value is number =>
  typeof value === "number" && Number.isFinite(value);

const isMacroAction = (value: unknown): value is MacroAction =>
  isRecord(value) &&
  typeof value.id === "string" &&
  value.type === "tap" &&
  typeof value.name === "string" &&
  typeof value.enabled === "boolean" &&
  isFiniteNumber(value.x) &&
  isFiniteNumber(value.y) &&
  isFiniteNumber(value.delayMs);

const isNamedMacro = (value: unknown): value is NamedMacro =>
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
    // Хранилище недоступно — список всё равно считаем пустым.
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
  return parsed;
};

export const saveMacros = (macros: NamedMacro[]): void => {
  try {
    localStorage.setItem(MACRO_STORAGE_KEY, JSON.stringify(macros));
  } catch (e) {
    console.warn("[Apricot][meitu-macros] Не удалось сохранить сценарии:", e);
  }
};

export const enabledSteps = (macro: Macro): MeituMacroStep[] =>
  macro.steps
    .filter((step) => step.enabled)
    .map((step) => ({ x: step.x, y: step.y, delayMs: step.delayMs }));
