import { isNamedMacro, type NamedMacro } from "@features/meitu/macroModel";
import type { AdjustmentRecipe, ToolModule } from "@shared/types";

export interface ProjectMacro extends NamedMacro {
  sourceMacroId: string;
  enabled: boolean;
}

export type ProjectMacroChain = ProjectMacro[];

const STORAGE_PREFIX = "apricot:project-macros:";
export const EMPTY_MACRO_CHAIN: ProjectMacroChain = [];

export const projectMacroModule = {
  id: "project-macros",
  name: "Макросы",
  iconName: "Layers",
  controls: [
    { type: "toggle", key: "enabled", label: "Включено", defaultValue: true },
    {
      type: "slider",
      key: "delayMs",
      label: "Задержка",
      min: 0,
      max: 30000,
      step: 1,
      unit: " мс",
      defaultValue: 0,
    },
  ],
  defaultValues: { enabled: true, delayMs: 0 },
} as const satisfies ToolModule;

export const instantiateMacro = (source: NamedMacro, sourceMacroId = source.id): ProjectMacro => ({
  ...source,
  id: crypto.randomUUID(),
  sourceMacroId,
  enabled: true,
  steps: source.steps.map((step) => ({ ...step })),
});

export const duplicateMacro = (macro: ProjectMacro): ProjectMacro => ({
  ...instantiateMacro(macro, macro.sourceMacroId),
  enabled: macro.enabled,
});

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

const isProjectMacro = (value: unknown): value is ProjectMacro =>
  isNamedMacro(value) &&
  "sourceMacroId" in value &&
  typeof value.sourceMacroId === "string" &&
  "enabled" in value &&
  typeof value.enabled === "boolean";

export function loadMacroRecipes(projectId: string, photoIds: string[]) {
  const recipes: Record<string, AdjustmentRecipe> = {};
  const saved = localStorage.getItem(STORAGE_PREFIX + projectId);
  if (!saved) return recipes;

  const chains: unknown = JSON.parse(saved);
  if (!chains || typeof chains !== "object") return recipes;

  for (const id of photoIds) {
    const chain = (chains as Record<string, unknown>)[id];
    if (Array.isArray(chain) && chain.every(isProjectMacro)) {
      recipes[id] = withMacroChain(id, undefined, chain);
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
