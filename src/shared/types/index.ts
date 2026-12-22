import type { MeituTemplateBinding } from "@features/meitu-templates/templateBindings";
import type { ProjectMacroChain } from "@features/project-macros/projectMacroModel";

export type ViewMode = "after" | "before" | "split";

export interface PhotoItem {
  id: string;
  name: string;
  path: string;
  processedPath?: string;
  undoCount?: number;
  appliedSignature?: string | null;
  thumbnailPath?: string;
  liked?: boolean;
  width: number;
  height: number;
}

export interface AdjustmentRecipe {
  photoId: string;
  version: number;
  modules: Record<string, Record<string, number | boolean | string>>;
  macroChain?: ProjectMacroChain;
  templateChain?: MeituTemplateBinding[];
}

export type ToolControlSchema =
  | {
      type: "slider";
      key: string;
      label: string;
      min: number;
      max: number;
      step: number;
      defaultValue: number;
      unit?: string;
    }
  | {
      type: "toggle";
      key: string;
      label: string;
      defaultValue: boolean;
    };

export interface ToolModule {
  id: string;
  name: string;
  iconName: string;
  controls: ToolControlSchema[];
  defaultValues: Record<string, number | boolean | string>;
}

export interface Project {
  id: string;
  name: string;
  modifiedAt: number;
  photos: PhotoItem[];
}
