import { MACRO_ICONS, resolveMacroAppearance } from "@features/macro-appearance/macroAppearance";
import { readMeituTemplateBindings } from "@features/meitu-templates/templateBindings";
import { studioAccentStyle } from "@shared/tokens/studioAccent";
import { StudioButton, StudioSection } from "@shared/ui";
import { useLayoutEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { EMPTY_TEMPLATE_CHAIN } from "./projectTemplateModel";

function TemplatePosition({ position }: { position?: number }) {
  const previous = useRef(position);
  useLayoutEffect(() => {
    if (position !== undefined) previous.current = position;
  }, [position]);

  return (
    <span
      aria-hidden
      className={`pointer-events-none absolute top-2 right-2 grid h-5 min-w-5 place-items-center rounded-full bg-[color-mix(in_srgb,var(--studio-accent)_20%,#1C1C1E)] px-1 text-[11px] leading-none font-semibold text-[var(--studio-accent)] tabular-nums ring-1 ring-[color-mix(in_srgb,var(--studio-accent)_38%,transparent)] ring-inset transition-[opacity,scale,background-color] duration-200 ease-out motion-reduce:transition-none ${
        position === undefined ? "scale-90 opacity-0" : "scale-100 opacity-100"
      }`}
    >
      {position ?? previous.current}
    </span>
  );
}

export function ProjectMacroPanel() {
  const [{ templates, catalogError }] = useState(() => {
    try {
      return { templates: readMeituTemplateBindings(), catalogError: false };
    } catch {
      return { templates: [], catalogError: true };
    }
  });
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const chain = useEditorStore(
    (state) =>
      (activePhotoId && state.recipes[activePhotoId]?.templateChain) || EMPTY_TEMPLATE_CHAIN
  );
  const updateChain = useEditorStore((state) => state.updateTemplateChain);

  const catalog = new Map(templates.map((template) => [template.id, template]));
  const tiles = new Map(catalog);
  const positions = new Map<string, number>();
  for (const entry of chain) {
    const id = entry.id;
    if (!positions.has(id)) positions.set(id, positions.size + 1);
    if (tiles.get(id)?.meituName !== entry.meituName) tiles.set(id, entry);
  }

  return (
    <StudioSection title="Шаблоны">
      {tiles.size > 0 ? (
        <div className="grid grid-cols-[repeat(auto-fill,minmax(72px,1fr))] gap-2">
          {Array.from(tiles, ([id, template]) => {
            const appearance = resolveMacroAppearance(template.appearance);
            const position = positions.get(id);
            const available = catalog.get(id)?.meituName === template.meituName;
            return (
              <div
                key={id}
                className="relative min-w-0 max-w-28"
                style={studioAccentStyle(appearance.color)}
              >
                <StudioButton
                  label={template.meituName}
                  description={
                    !available
                      ? "Шаблон недоступен"
                      : position === undefined
                        ? undefined
                        : `Порядок ${position}`
                  }
                  pressed={position !== undefined}
                  active={position !== undefined}
                  muted={position === undefined}
                  icon={MACRO_ICONS[appearance.icon].icon}
                  accent={appearance.color}
                  variant="secondary"
                  tile
                  disabled={!activePhotoId || isProcessing}
                  onClick={() => {
                    if (!activePhotoId) return;
                    updateChain(activePhotoId, (current) =>
                      current.some((entry) => entry.id === id)
                        ? current.filter((entry) => entry.id !== id)
                        : available
                          ? [...current, template]
                          : current
                    );
                  }}
                />
                <TemplatePosition position={position} />
              </div>
            );
          })}
        </div>
      ) : (
        <p className="text-xs text-white/60">Привяжите шаблон на вкладке «Шаблоны».</p>
      )}
      {catalogError && (
        <p className="text-xs text-white/60">Не удалось загрузить каталог шаблонов.</p>
      )}
      {tiles.size > 0 && !activePhotoId && (
        <p className="text-xs text-white/60">Выберите фото, чтобы задать шаблоны.</p>
      )}
    </StudioSection>
  );
}
