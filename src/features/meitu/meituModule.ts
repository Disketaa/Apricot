import type { ToolModule } from "@shared/types";

export interface MeituPreset {
  id: string;
  label: string;
  iconName: "Feather" | "Sparkles" | "Sun";
  values: {
    face: number;
    looks: number;
    concealer: number;
    texture: number;
    filter: number;
  };
}

export const MEITU_PRESETS: MeituPreset[] = [
  {
    id: "natural",
    label: "Лёгкий",
    iconName: "Feather",
    values: {
      face: 65,
      looks: 30,
      concealer: 70,
      texture: 70,
      filter: 30,
    },
  },
  {
    id: "standard",
    label: "Стандарт",
    iconName: "Sparkles",
    values: {
      face: 100,
      looks: 50,
      concealer: 100,
      texture: 100,
      filter: 50,
    },
  },
  {
    id: "glam",
    label: "Максимум",
    iconName: "Sun",
    values: {
      face: 100,
      looks: 80,
      concealer: 100,
      texture: 100,
      filter: 75,
    },
  },
];

export const meituModule: ToolModule = {
  id: "meitu",
  name: "Параметры",
  iconName: "Sparkles",
  controls: [
    {
      type: "slider",
      key: "face",
      label: "Лицо",
      min: 0,
      max: 100,
      step: 1,
      defaultValue: 100,
      unit: "%",
    },
    {
      type: "slider",
      key: "looks",
      label: "Образы",
      min: 0,
      max: 100,
      step: 1,
      defaultValue: 50,
      unit: "%",
    },
    {
      type: "slider",
      key: "concealer",
      label: "Консилер",
      min: 0,
      max: 100,
      step: 1,
      defaultValue: 100,
      unit: "%",
    },
    {
      type: "slider",
      key: "texture",
      label: "Текстура",
      min: 0,
      max: 100,
      step: 1,
      defaultValue: 100,
      unit: "%",
    },
    {
      type: "slider",
      key: "filter",
      label: "Фильтры",
      min: 0,
      max: 100,
      step: 1,
      defaultValue: 50,
      unit: "%",
    },
  ],
  defaultValues: {
    face: 100,
    looks: 50,
    concealer: 100,
    texture: 100,
    filter: 50,
  },
};
