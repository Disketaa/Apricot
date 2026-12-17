import type { StudioAccent } from "@shared/tokens/studioAccent";
import { StudioButton, StudioDialog, StudioGalleryItem, StudioIconButton } from "@shared/ui";
import { Check, Circle } from "lucide-react";

import {
  MACRO_COLOR_LABELS,
  MACRO_ICONS,
  type MacroAppearance,
  macroAppearanceModule,
} from "./macroAppearance";

interface Props {
  name: string;
  appearance: MacroAppearance;
  onChange: (appearance: MacroAppearance) => void;
  onCancel: () => void;
  onSave: (appearance: MacroAppearance) => void;
}

const colors = Object.keys(MACRO_COLOR_LABELS) as StudioAccent[];
const icons = Object.keys(MACRO_ICONS) as MacroAppearance["icon"][];

export function MacroAppearanceDialog({ name, appearance, onChange, onCancel, onSave }: Props) {
  const previewIcon = MACRO_ICONS[appearance.icon].icon;

  return (
    <StudioDialog title={macroAppearanceModule.name} onCancel={onCancel}>
      <div className="flex flex-col gap-4">
        <StudioGalleryItem label={name} icon={previewIcon} accent={appearance.color} />
        <fieldset className="flex flex-wrap gap-2">
          <legend className="mb-2 text-xs font-medium text-white/70">Цвет</legend>
          {colors.map((color) => (
            <StudioIconButton
              key={color}
              label={MACRO_COLOR_LABELS[color]}
              icon={appearance.color === color ? Check : Circle}
              accent={color}
              pressed={appearance.color === color}
              onClick={() => onChange({ ...appearance, color })}
            />
          ))}
        </fieldset>
        <fieldset>
          <legend className="mb-2 text-xs font-medium text-white/70">Иконка</legend>
          <div className="grid grid-cols-[repeat(auto-fill,32px)] gap-2">
            {icons.map((icon) => (
              <StudioIconButton
                key={icon}
                label={MACRO_ICONS[icon].label}
                icon={MACRO_ICONS[icon].icon}
                accent={appearance.icon === icon ? appearance.color : undefined}
                pressed={appearance.icon === icon}
                onClick={() => onChange({ ...appearance, icon })}
              />
            ))}
          </div>
        </fieldset>
        <div className="grid grid-cols-2 gap-2">
          <StudioButton label="Отмена" variant="secondary" onClick={onCancel} />
          <StudioButton label="Сохранить" onClick={() => onSave(appearance)} />
        </div>
      </div>
    </StudioDialog>
  );
}
