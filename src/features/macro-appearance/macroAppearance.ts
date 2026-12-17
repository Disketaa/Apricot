import { STUDIO_ACCENTS, type StudioAccent } from "@shared/tokens/studioAccent";
import type { ToolModule } from "@shared/types";
import {
  Aperture,
  Brush,
  Camera,
  Contrast,
  Crop,
  Droplets,
  Eclipse,
  Eraser,
  Eye,
  Feather,
  Film,
  Flame,
  Flower2,
  Focus,
  Frame,
  Gem,
  Heart,
  Image,
  Layers,
  Leaf,
  Lightbulb,
  Maximize,
  Moon,
  Mountain,
  Palette,
  Rainbow,
  RotateCw,
  ScanFace,
  SlidersHorizontal,
  Smile,
  Snowflake,
  Sparkles,
  Star,
  Sun,
  WandSparkles,
  Zap,
} from "lucide-react";

export const macroAppearanceModule = {
  id: "macro-appearance",
  name: "Оформление сценария",
  iconName: "Palette",
  controls: [],
  defaultValues: { color: "neutral", icon: "wand" },
} as const satisfies ToolModule;

export const MACRO_ICONS = {
  wand: { icon: WandSparkles, label: "Волшебная палочка" },
  face: { icon: ScanFace, label: "Лицо" },
  sparkles: { icon: Sparkles, label: "Блеск" },
  sun: { icon: Sun, label: "Свет" },
  palette: { icon: Palette, label: "Палитра" },
  droplets: { icon: Droplets, label: "Капли" },
  focus: { icon: Focus, label: "Фокус" },
  aperture: { icon: Aperture, label: "Диафрагма" },
  contrast: { icon: Contrast, label: "Контраст" },
  sliders: { icon: SlidersHorizontal, label: "Регуляторы" },
  layers: { icon: Layers, label: "Слои" },
  crop: { icon: Crop, label: "Кадрирование" },
  brush: { icon: Brush, label: "Кисть" },
  eraser: { icon: Eraser, label: "Ластик" },
  eye: { icon: Eye, label: "Глаз" },
  smile: { icon: Smile, label: "Улыбка" },
  feather: { icon: Feather, label: "Перо" },
  heart: { icon: Heart, label: "Сердце" },
  moon: { icon: Moon, label: "Луна" },
  eclipse: { icon: Eclipse, label: "Затмение" },
  rainbow: { icon: Rainbow, label: "Радуга" },
  lightbulb: { icon: Lightbulb, label: "Лампа" },
  frame: { icon: Frame, label: "Рамка" },
  image: { icon: Image, label: "Изображение" },
  camera: { icon: Camera, label: "Камера" },
  rotate: { icon: RotateCw, label: "Поворот" },
  maximize: { icon: Maximize, label: "Масштаб" },
  flower: { icon: Flower2, label: "Цветок" },
  star: { icon: Star, label: "Звезда" },
  snowflake: { icon: Snowflake, label: "Снежинка" },
  flame: { icon: Flame, label: "Огонь" },
  leaf: { icon: Leaf, label: "Лист" },
  mountain: { icon: Mountain, label: "Горы" },
  gem: { icon: Gem, label: "Кристалл" },
  film: { icon: Film, label: "Плёнка" },
  zap: { icon: Zap, label: "Молния" },
} as const;

export const MACRO_COLOR_LABELS: Record<StudioAccent, string> = {
  neutral: "Нейтральный",
  apricot: "Абрикосовый",
  rose: "Розовый",
  lavender: "Лавандовый",
  sky: "Голубой",
  mint: "Мятный",
};

export interface MacroAppearance {
  color: StudioAccent;
  icon: keyof typeof MACRO_ICONS;
}

export function resolveMacroAppearance(value: unknown): MacroAppearance {
  const appearance = value as Partial<MacroAppearance> | null | undefined;
  const { color, icon } = appearance ?? {};
  return {
    color:
      typeof color === "string" && Object.prototype.hasOwnProperty.call(STUDIO_ACCENTS, color)
        ? color
        : macroAppearanceModule.defaultValues.color,
    icon:
      typeof icon === "string" && Object.prototype.hasOwnProperty.call(MACRO_ICONS, icon)
        ? icon
        : macroAppearanceModule.defaultValues.icon,
  };
}
