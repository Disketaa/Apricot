export interface MeituTemplateBinding {
  id: string;
  meituName: string;
}

const STORAGE_KEY = "apricot:meitu-template-bindings";

type BindingStorage = Pick<Storage, "getItem" | "setItem">;

function isBinding(value: unknown): value is MeituTemplateBinding {
  return (
    typeof value === "object" &&
    value !== null &&
    "id" in value &&
    typeof value.id === "string" &&
    Boolean(value.id.trim()) &&
    "meituName" in value &&
    typeof value.meituName === "string" &&
    Boolean(value.meituName.trim())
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
  const next = [...existing, { id: crypto.randomUUID(), meituName }];
  storage.setItem(STORAGE_KEY, JSON.stringify(next));
  return next;
}
