import {
  MACRO_ICONS,
  type MacroAppearance,
  resolveMacroAppearance,
} from "@features/macro-appearance/macroAppearance";
import { MacroAppearanceDialog } from "@features/macro-appearance/MacroAppearanceDialog";
import {
  type MeituTemplateBinding,
  registerMeituTemplate,
  updateMeituTemplateAppearance,
} from "@features/meitu-templates/templateBindings";
import { STUDIO_ACCENTS } from "@shared/tokens/studioAccent";
import { StudioButton, StudioIconButton, StudioTextInput } from "@shared/ui";
import { Layers, Palette, Plus, Smartphone } from "lucide-react";
import { useState } from "react";

interface MeituTemplatesWorkspaceProps {
  bindings: MeituTemplateBinding[];
  catalogError: string;
  openingMeitu: boolean;
  disabled: boolean;
  onOpenMeitu: () => void;
  onBindingsChange: (bindings: MeituTemplateBinding[]) => void;
}

export function MeituTemplatesWorkspace({
  bindings,
  catalogError,
  openingMeitu,
  disabled,
  onOpenMeitu,
  onBindingsChange,
}: MeituTemplatesWorkspaceProps) {
  const [name, setName] = useState("");
  const [registrationError, setRegistrationError] = useState("");
  const [appearanceId, setAppearanceId] = useState<string | null>(null);
  const [appearanceDraft, setAppearanceDraft] = useState<MacroAppearance | null>(null);
  const appearanceTarget = bindings.find((binding) => binding.id === appearanceId) ?? null;

  const register = () => {
    if (disabled || catalogError || !name.trim()) return;
    try {
      onBindingsChange(registerMeituTemplate(name));
      setName("");
      setRegistrationError("");
    } catch (error) {
      setRegistrationError(error instanceof Error ? error.message : String(error));
    }
  };

  const saveAppearance = (id: string, appearance: MeituTemplateBinding["appearance"]) => {
    setAppearanceId(null);
    if (!appearance) return;
    try {
      onBindingsChange(updateMeituTemplateAppearance(id, appearance));
      setRegistrationError("");
    } catch (error) {
      setRegistrationError(error instanceof Error ? error.message : String(error));
    }
  };

  return (
    <div className="@container mx-auto max-w-4xl">
      <header className="flex flex-col gap-4 @xl:flex-row @xl:items-end @xl:justify-between">
        <div className="min-w-0">
          <p className="text-xs font-medium tracking-wide text-white/35">APRICOT / ШАБЛОНЫ</p>
          <h1 className="mt-4 text-3xl font-semibold tracking-tight">Шаблоны Meitu</h1>
          <p className="mt-2 text-sm text-white/45">
            Сохраните шаблон в Meitu, затем добавьте его по имени в Apricot.
          </p>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-2">
          <span className="text-xs text-white/50">Основной профиль</span>
          <div className="shrink-0">
            <StudioButton
              icon={Smartphone}
              label={openingMeitu ? "Открываем Meitu…" : "Открыть Meitu"}
              variant="secondary"
              disabled={disabled || openingMeitu}
              onClick={onOpenMeitu}
            />
          </div>
        </div>
      </header>

      <section
        aria-labelledby="meitu-template-library"
        className="mt-10 overflow-hidden rounded-xl border border-white/[0.08] bg-[#171719]"
      >
        <div className="flex flex-col gap-4 p-6">
          <div className="flex items-center gap-2">
            <h2 id="meitu-template-library" className="text-sm font-semibold text-white/90">
              Библиотека
            </h2>
            {!catalogError ? (
              <span
                aria-label={`Шаблонов: ${bindings.length}`}
                aria-live="polite"
                className="rounded-full bg-white/[0.06] px-2 py-0.5 text-xs text-white/60 tabular-nums"
              >
                {bindings.length}
              </span>
            ) : null}
          </div>

          <fieldset
            className="flex min-w-0 flex-col gap-2 @sm:flex-row @sm:items-end"
            disabled={disabled || Boolean(catalogError)}
          >
            <label className="flex min-w-0 flex-1 flex-col gap-1 text-xs text-white/60">
              Полное имя в Meitu
              <StudioTextInput
                placeholder="Например, Молочный тон"
                value={name}
                onChange={(value) => {
                  setName(value);
                  setRegistrationError("");
                }}
                onEnter={register}
              />
            </label>
            <div className="shrink-0 self-start @sm:w-36 @sm:self-end">
              <StudioButton
                icon={Plus}
                label="Добавить"
                disabled={disabled || Boolean(catalogError) || !name.trim()}
                onClick={register}
              />
            </div>
          </fieldset>

          {catalogError || registrationError ? (
            <p className="text-xs text-red-400" role="alert">
              {catalogError || registrationError}
            </p>
          ) : null}
        </div>

        {!catalogError &&
          (bindings.length ? (
            <ul className="divide-y divide-white/[0.06] border-t border-white/[0.08]">
              {bindings.map((binding) => {
                const appearance = resolveMacroAppearance(binding.appearance);
                const Icon = MACRO_ICONS[appearance.icon].icon;
                return (
                  <li key={binding.id} className="flex min-w-0 items-center gap-3 px-6 py-2">
                    <span
                      className="grid size-8 shrink-0 place-items-center rounded-lg bg-white/[0.05]"
                      style={{ color: STUDIO_ACCENTS[appearance.color] }}
                    >
                      <Icon size={15} strokeWidth={1.5} />
                    </span>
                    <span className="min-w-0 flex-1 text-sm wrap-anywhere text-white/85">
                      {binding.meituName}
                    </span>
                    <StudioIconButton
                      icon={Palette}
                      label={`Оформление шаблона ${binding.meituName}`}
                      variant="ghost"
                      accent={appearance.color}
                      disabled={disabled}
                      onClick={() => setAppearanceId(binding.id)}
                    />
                  </li>
                );
              })}
            </ul>
          ) : (
            <div className="flex items-center gap-3 border-t border-white/[0.08] px-6 py-4">
              <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-white/[0.05] text-white/45">
                <Layers size={18} strokeWidth={1.5} />
              </span>
              <div className="min-w-0">
                <p className="text-sm font-medium text-white/80">Пока нет привязок</p>
                <p className="mt-0.5 text-xs text-white/50">
                  Добавленные шаблоны появятся здесь и в бенчмарке.
                </p>
              </div>
            </div>
          ))}
      </section>

      {appearanceTarget && (
        <MacroAppearanceDialog
          key={appearanceTarget.id}
          name={appearanceTarget.meituName}
          appearance={appearanceDraft ?? resolveMacroAppearance(appearanceTarget.appearance)}
          onChange={setAppearanceDraft}
          onCancel={() => {
            setAppearanceDraft(null);
            setAppearanceId(null);
          }}
          onSave={(appearance) => {
            setAppearanceDraft(null);
            saveAppearance(appearanceTarget.id, appearance);
          }}
        />
      )}
    </div>
  );
}
