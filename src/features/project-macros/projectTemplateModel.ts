import {
  type MeituTemplateBinding,
  readMeituTemplateBindings,
} from "@features/meitu-templates/templateBindings";
import type { AdjustmentRecipe, PhotoItem } from "@shared/types";

export const EMPTY_TEMPLATE_CHAIN: MeituTemplateBinding[] = [];

const STORAGE_PREFIX = "apricot:project-native-templates:";
type TemplateStorage = Pick<Storage, "getItem" | "setItem">;

function validChain(value: unknown): value is MeituTemplateBinding[] {
  return (
    Array.isArray(value) &&
    value.every(
      (entry) =>
        entry &&
        typeof entry.id === "string" &&
        Boolean(entry.id.trim()) &&
        typeof entry.meituName === "string" &&
        Boolean(entry.meituName.trim())
    ) &&
    new Set(value.map(({ id }) => id)).size === value.length &&
    new Set(value.map(({ meituName }) => meituName)).size === value.length
  );
}

function identityChain(chain: MeituTemplateBinding[]): MeituTemplateBinding[] {
  return chain.map(({ id, meituName }) => ({ id, meituName }));
}

export function withTemplateChain(
  photoId: string,
  recipe: AdjustmentRecipe | undefined,
  chain: MeituTemplateBinding[]
): AdjustmentRecipe {
  if (!validChain(chain)) throw new Error("Некорректная последовательность шаблонов.");
  return {
    photoId,
    version: 1,
    modules: {},
    ...recipe,
    templateChain: identityChain(chain),
  };
}

function readStoredChains(
  projectId: string,
  storage: TemplateStorage
): Record<string, MeituTemplateBinding[]> {
  const saved = storage.getItem(STORAGE_PREFIX + projectId);
  if (saved === null) return {};
  const data: unknown = JSON.parse(saved);
  if (
    !data ||
    typeof data !== "object" ||
    Array.isArray(data) ||
    !Object.values(data).every(validChain)
  ) {
    throw new Error("Не удалось прочитать шаблоны проекта.");
  }
  return data as Record<string, MeituTemplateBinding[]>;
}

export function loadTemplateRecipes(
  projectId: string,
  photoIds: string[],
  recipes: Record<string, AdjustmentRecipe>,
  storage: TemplateStorage = localStorage
): Record<string, AdjustmentRecipe> {
  const chains = readStoredChains(projectId, storage);
  const next = { ...recipes };
  for (const id of photoIds) {
    const chain = chains[id];
    if (chain?.length) next[id] = withTemplateChain(id, recipes[id], chain);
  }
  return next;
}

export function saveTemplateRecipes(
  projectId: string,
  recipes: Record<string, AdjustmentRecipe>,
  storage: TemplateStorage = localStorage
) {
  // Do not silently overwrite an unreadable saved chain.
  readStoredChains(projectId, storage);
  const chains = Object.fromEntries(
    Object.values(recipes).flatMap((recipe) => {
      const chain = recipe.templateChain;
      if (!chain?.length) return [];
      if (!validChain(chain)) throw new Error("Некорректная последовательность шаблонов.");
      return [[recipe.photoId, identityChain(chain)]];
    })
  );
  storage.setItem(STORAGE_PREFIX + projectId, JSON.stringify(chains));
}

export function resolveProjectTemplateChain(
  chain: MeituTemplateBinding[],
  storage: TemplateStorage = localStorage
): MeituTemplateBinding[] {
  if (!validChain(chain)) throw new Error("Некорректная последовательность шаблонов.");
  const catalog = new Map(
    readMeituTemplateBindings(storage).map((binding) => [binding.id, binding])
  );
  return chain.map((entry) => {
    const binding = catalog.get(entry.id);
    if (!binding || binding.meituName !== entry.meituName) {
      throw new Error(`Шаблон «${entry.meituName}» больше не привязан. Выберите его заново.`);
    }
    return { ...binding };
  });
}

// Appearance is presentation only. Exact native identity and order affect the edit.
export function appliedTemplateChainSignature(chain: MeituTemplateBinding[]): string {
  return JSON.stringify({
    kind: "meitu-native-template-chain",
    version: 1,
    templates: identityChain(chain),
  });
}

export function canApplyProjectTemplateChain(photo: PhotoItem, signature: string) {
  return Boolean(signature) && (!photo.processedPath || photo.appliedSignature !== signature);
}
