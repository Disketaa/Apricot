import { MACRO_ICONS, type MacroAppearance } from "@features/macro-appearance/macroAppearance";
import { STUDIO_ACCENTS } from "@shared/tokens/studioAccent";

export interface MeituTemplateBinding {
  id: string;
  meituName: string;
  appearance?: MacroAppearance;
  modifiedAt?: number;
}

const STORAGE_KEY = "apricot:meitu-template-bindings";

type BindingStorage = Pick<Storage, "getItem" | "setItem">;

function isAppearance(value: unknown): value is MacroAppearance {
  return (
    typeof value === "object" &&
    value !== null &&
    "color" in value &&
    typeof value.color === "string" &&
    value.color in STUDIO_ACCENTS &&
    "icon" in value &&
    typeof value.icon === "string" &&
    value.icon in MACRO_ICONS
  );
}

function isBinding(value: unknown): value is MeituTemplateBinding {
  return (
    typeof value === "object" &&
    value !== null &&
    "id" in value &&
    typeof value.id === "string" &&
    Boolean(value.id.trim()) &&
    "meituName" in value &&
    typeof value.meituName === "string" &&
    Boolean(value.meituName.trim()) &&
    (!("appearance" in value) ||
      value.appearance === undefined ||
      isAppearance(value.appearance)) &&
    (!("modifiedAt" in value) ||
      value.modifiedAt === undefined ||
      (typeof value.modifiedAt === "number" && Number.isFinite(value.modifiedAt)))
  );
}

export function readMeituTemplateBindings(
  storage: BindingStorage = localStorage
): MeituTemplateBinding[] {
  const saved = storage.getItem(STORAGE_KEY);
  if (saved === null) return [];

  let value: unknown;
  try {
    value = JSON.parse(saved);
  } catch {
    throw new Error("Не удалось прочитать список привязок Meitu.");
  }
  if (
    !Array.isArray(value) ||
    !value.every(isBinding) ||
    new Set(value.map(({ id }) => id)).size !== value.length ||
    new Set(value.map(({ meituName }) => meituName)).size !== value.length
  ) {
    throw new Error("Не удалось прочитать список привязок Meitu.");
  }
  return value;
}

export function registerMeituTemplate(
  meituName: string,
  storage: BindingStorage = localStorage
): MeituTemplateBinding[] {
  if (!meituName.trim()) throw new Error("Введите полное имя шаблона из Meitu.");

  const existing = readMeituTemplateBindings(storage);
  if (existing.some((binding) => binding.meituName === meituName)) {
    throw new Error("Шаблон с этим именем уже привязан.");
  }

  // This ID belongs to Apricot, not to Meitu; the native name remains exact.
  const next = [...existing, { id: crypto.randomUUID(), meituName, modifiedAt: Date.now() }];
  storage.setItem(STORAGE_KEY, JSON.stringify(next));
  return next;
}

export function deleteMeituTemplate(
  id: string,
  storage: BindingStorage = localStorage
): MeituTemplateBinding[] {
  const existing = readMeituTemplateBindings(storage);
  if (!existing.some((binding) => binding.id === id)) {
    throw new Error("Привязка шаблона не найдена.");
  }
  const next = existing.filter((binding) => binding.id !== id);
  storage.setItem(STORAGE_KEY, JSON.stringify(next));
  return next;
}

export function updateMeituTemplateAppearance(
  id: string,
  appearance: MacroAppearance,
  storage: BindingStorage = localStorage
): MeituTemplateBinding[] {
  const existing = readMeituTemplateBindings(storage);
  if (!existing.some((binding) => binding.id === id)) {
    throw new Error("Привязка шаблона не найдена.");
  }
  const next = existing.map((binding) =>
    binding.id === id ? { ...binding, appearance, modifiedAt: Date.now() } : binding
  );
  storage.setItem(STORAGE_KEY, JSON.stringify(next));
  return next;
}
