import { resolveMacroAppearance } from "@features/macro-appearance/macroAppearance";
import {
  enabledSteps,
  isNamedMacro,
  loadMacros,
  type NamedMacro,
} from "@features/meitu/macroModel";
import type { AdjustmentRecipe, PhotoItem, ToolModule } from "@shared/types";

export interface ProjectMacro extends NamedMacro {
  sourceMacroId: string;
}

export type ProjectMacroChain = ProjectMacro[];

const STORAGE_PREFIX = "apricot:project-macros:";
export const EMPTY_MACRO_CHAIN: ProjectMacroChain = [];

export const projectMacroModule = {
  id: "project-macros",
  name: "Сценарии",
  iconName: "Layers",
  controls: [],
  defaultValues: {},
} as const satisfies ToolModule;

export const instantiateMacro = (
  source: NamedMacro,
  sourceMacroId = source.id,
  instanceId: string = crypto.randomUUID()
): ProjectMacro => ({
  ...source,
  id: instanceId,
  sourceMacroId,
  appearance: source.appearance ? resolveMacroAppearance(source.appearance) : undefined,
  steps: source.steps.map((step) => ({ ...step })),
});

export const duplicateMacro = (macro: ProjectMacro): ProjectMacro =>
  instantiateMacro(macro, macro.sourceMacroId);

export const withMacroChain = (
  photoId: string,
  recipe: AdjustmentRecipe | undefined,
  macroChain: ProjectMacroChain
): AdjustmentRecipe => ({
  photoId,
  version: 1,
  modules: {},
  ...recipe,
  macroChain,
});

type StoredProjectMacro = ProjectMacro & { enabled?: boolean };

const isStoredProjectMacro = (value: unknown): value is StoredProjectMacro =>
  isNamedMacro(value) &&
  "sourceMacroId" in value &&
  typeof value.sourceMacroId === "string" &&
  (!("enabled" in value) || typeof value.enabled === "boolean");

export function loadMacroRecipes(projectId: string, photoIds: string[]) {
  const recipes: Record<string, AdjustmentRecipe> = {};
  const saved = localStorage.getItem(STORAGE_PREFIX + projectId);
  if (!saved) return recipes;

  const chains: unknown = JSON.parse(saved);
  if (!chains || typeof chains !== "object") return recipes;

  for (const id of photoIds) {
    const chain = (chains as Record<string, unknown>)[id];
    if (Array.isArray(chain) && chain.every(isStoredProjectMacro)) {
      const selected = new Set<string>();
      const entries = chain.flatMap(({ enabled, ...scenario }) => {
        if (enabled === false || selected.has(scenario.sourceMacroId)) return [];
        selected.add(scenario.sourceMacroId);
        return [scenario];
      });
      recipes[id] = withMacroChain(id, undefined, entries);
    }
  }
  return recipes;
}

export function saveMacroRecipes(projectId: string, recipes: Record<string, AdjustmentRecipe>) {
  const chains = Object.fromEntries(
    Object.values(recipes)
      .filter((recipe) => recipe.macroChain?.length)
      .map((recipe) => [recipe.photoId, recipe.macroChain])
  );
  localStorage.setItem(STORAGE_PREFIX + projectId, JSON.stringify(chains));
}

export function appliedChainSignature(chain: ProjectMacroChain): string {
  const saved = new Map(loadMacros().map((macro) => [macro.id, macro]));
  return canonicalSignature(
    chain.map((entry) => {
      const macro = saved.get(entry.sourceMacroId) ?? entry;
      return {
        sourceMacroId: entry.sourceMacroId,
        width: macro.width,
        height: macro.height,
        steps: enabledSteps(macro),
      };
    })
  );
}

function canonicalSignature(entries: { sourceMacroId: string }[]) {
  return JSON.stringify(
    [...entries].sort((a, b) =>
      a.sourceMacroId < b.sourceMacroId ? -1 : Number(a.sourceMacroId > b.sourceMacroId)
    )
  );
}

export function canApplyProjectMacroChain(photo: PhotoItem, signature: string) {
  if (!photo.processedPath) return true;
  if (!photo.appliedSignature || photo.appliedSignature === signature) return false;
  try {
    // Older results stored the signatures in replay order.
    const entries = JSON.parse(photo.appliedSignature);
    if (
      Array.isArray(entries) &&
      entries.every((entry) => typeof entry?.sourceMacroId === "string")
    ) {
      return canonicalSignature(entries) !== signature;
    }
  } catch {
    // Preserve eligibility for results with older, incompatible signatures.
  }
  return true;
}
