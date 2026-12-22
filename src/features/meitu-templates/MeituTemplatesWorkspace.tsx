import {
  MACRO_ICONS,
  type MacroAppearance,
  resolveMacroAppearance,
} from "@features/macro-appearance/macroAppearance";
import { MacroAppearanceDialog } from "@features/macro-appearance/MacroAppearanceDialog";
import {
  deleteMeituTemplate,
  type MeituTemplateBinding,
  registerMeituTemplate,
  updateMeituTemplateAppearance,
} from "@features/meitu-templates/templateBindings";
import {
  StudioButton,
  StudioConfirmDialog,
  StudioGalleryItem,
  StudioGalleryPage,
} from "@shared/ui";
import { Clock, Smartphone } from "lucide-react";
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
  const [deleting, setDeleting] = useState<MeituTemplateBinding | null>(null);
  const [deleteError, setDeleteError] = useState("");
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

  const confirmDelete = () => {
    if (!deleting) return;
    try {
      onBindingsChange(deleteMeituTemplate(deleting.id));
      setDeleting(null);
      setDeleteError("");
    } catch (error) {
      setDeleteError(error instanceof Error ? error.message : String(error));
    }
  };

  return (
    <>
      {deleting && (
        <StudioConfirmDialog
          title="Удалить шаблон?"
          description={`Привязка «${deleting.meituName}» будет удалена из Apricot. Шаблон в Meitu не затрагивается.`}
          error={deleteError}
          onCancel={() => {
            setDeleting(null);
            setDeleteError("");
          }}
          onConfirm={confirmDelete}
        />
      )}
      <StudioGalleryPage
        eyebrow="APRICOT / ШАБЛОНЫ"
        title="Шаблоны Meitu"
        subtitle="Сохраните шаблон в Meitu, затем добавьте его по имени в Apricot."
        createAction={
          <StudioButton
            icon={Smartphone}
            label={openingMeitu ? "Открываем Meitu…" : "Открыть Meitu"}
            variant="secondary"
            accent="apricot"
            disabled={disabled || openingMeitu}
            onClick={onOpenMeitu}
          />
        }
        createTitle="Новый шаблон"
        createHint="Введите точное имя сохранённого шаблона в Meitu."
        placeholder="Например, Молочный тон"
        name={name}
        onNameChange={(value) => {
          setName(value);
          setRegistrationError("");
        }}
        onCreate={register}
        creating={disabled || Boolean(catalogError)}
        error={catalogError || registrationError}
        sectionTitle="Библиотека"
        count={bindings.length}
        emptyText="Пока нет привязок. Добавленные шаблоны появятся здесь и в бенчмарке."
        empty={!catalogError && bindings.length === 0}
      >
        {!catalogError &&
          bindings.map((binding) => {
            const appearance = resolveMacroAppearance(binding.appearance);
            const Icon = MACRO_ICONS[appearance.icon].icon;
            return (
              <StudioGalleryItem
                key={binding.id}
                label={binding.meituName}
                icon={Icon}
                accent={appearance.color}
                disabled={disabled}
                compact
                onDelete={() => {
                  setDeleteError("");
                  setDeleting(binding);
                }}
                meta={
                  binding.modifiedAt ? (
                    <>
                      <Clock size={12} strokeWidth={1.5} className="shrink-0 text-white/30" />
                      <span>{new Date(binding.modifiedAt).toLocaleDateString("ru-RU")}</span>
                    </>
                  ) : undefined
                }
                onOpen={() => setAppearanceId(binding.id)}
              />
            );
          })}
      </StudioGalleryPage>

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
    </>
  );
}
