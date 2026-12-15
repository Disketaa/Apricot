import { MEITU_PRESETS, meituModule, type MeituPreset } from "@features/meitu/meituModule";
import { openPhotoInMeitu, saveProjectResult, stopMeitu } from "@shared/lib/tauri";
import { StudioButton, StudioSection, StudioSlider, StudioToggle } from "@shared/ui";
import { Feather, Sparkles, Sun } from "lucide-react";
import React, { useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const PRESET_ICONS = {
  Feather,
  Sparkles,
  Sun,
} as const;

export const Inspector: React.FC = () => {
  const [values, setValues] = useState<Record<string, number | boolean | string>>(
    meituModule.defaultValues
  );
  const project = useEditorStore((state) => state.project);
  const logs = useEditorStore((state) => state.logs);
  const addLog = useEditorStore((state) => state.addLog);
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const selectedPresetId = useEditorStore((state) => state.selectedPresetId);
  const setSelectedPresetId = useEditorStore((state) => state.setSelectedPresetId);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const setProcessing = useEditorStore((state) => state.setProcessing);
  const setProcessedPath = useEditorStore((state) => state.setProcessedPath);

  const activePhoto = photos.find((p) => p.id === activePhotoId) ?? null;

  const updateValue = (key: string, value: number | boolean | string) => {
    setValues((prev) => ({ ...prev, [key]: value }));
  };

  const handleSelectPreset = async (preset: MeituPreset) => {
    setSelectedPresetId(preset.id);
    setValues(preset.values);
    addLog(`Выбран пресет: ${preset.label}`);

    if (!activePhoto || !project || isProcessing) return;

    setProcessing(
      true,
      {
        stage: `Пресет «${preset.label}»...`,
        percent: 10,
        etaSeconds: 18,
      },
      activePhoto.id
    );
    try {
      const res = await openPhotoInMeitu(activePhoto.path, preset.values);
      res.logs.forEach((step) => addLog(step));
      if (res.processedPath) {
        const saved = await saveProjectResult(project.id, activePhoto.id, res.processedPath);
        const result = saved.photos.find((item) => item.id === activePhoto.id);
        if (result?.processedPath) setProcessedPath(activePhoto.id, result.processedPath);
      }
    } catch (err) {
      addLog(`Ошибка пресета: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      try {
        await stopMeitu();
      } catch (error) {
        addLog(`Не удалось закрыть Meitu: ${String(error)}`);
      }
      setProcessing(false);
    }
  };

  const applyValues = async (target: Record<string, number | boolean | string>, label: string) => {
    if (!activePhoto || !project || isProcessing) return;
    setProcessing(true, { stage: label, percent: 20, etaSeconds: 18 }, activePhoto.id);
    addLog(label);
    try {
      const res = await openPhotoInMeitu(activePhoto.path, {
        face: Number(target.face ?? 100),
        looks: Number(target.looks ?? 50),
        concealer: Number(target.concealer ?? 100),
        texture: Number(target.texture ?? 100),
        filter: Number(target.filter ?? 50),
      });
      res.logs.forEach((step) => addLog(step));
      if (project && activePhotoId && res.processedPath) {
        const saved = await saveProjectResult(project.id, activePhotoId, res.processedPath);
        const result = saved.photos.find((item) => item.id === activePhotoId);
        if (result?.processedPath) setProcessedPath(activePhotoId, result.processedPath);
      }
    } catch (err) {
      addLog(`Ошибка применения: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      try {
        await stopMeitu();
      } catch (error) {
        addLog(`Не удалось закрыть Meitu: ${String(error)}`);
      }
      setProcessing(false);
    }
  };

  const handleApply = () => applyValues(values, "Применение параметров Meitu...");

  const handleResetToMeituDefaults = () => {
    setValues(meituModule.defaultValues);
    void applyValues(meituModule.defaultValues, "Сброс к настройкам Meitu...");
  };

  return (
    <aside className="flex h-full w-[280px] shrink-0 flex-col overflow-y-auto border-l border-white/[0.12] bg-[#1C1C1E]/45 backdrop-blur-2xl backdrop-saturate-180">
      <StudioSection title="Пресеты">
        <div className="grid grid-cols-3 gap-2">
          {MEITU_PRESETS.map((preset) => (
            <StudioButton
              key={preset.id}
              label={preset.label}
              icon={PRESET_ICONS[preset.iconName]}
              tile
              variant="secondary"
              active={selectedPresetId === preset.id}
              disabled={isProcessing}
              onClick={() => handleSelectPreset(preset)}
            />
          ))}
        </div>
      </StudioSection>

      <StudioSection title={meituModule.name} defaultOpen={false}>
        {meituModule.controls.map((control) => {
          if (control.type === "slider") {
            return (
              <StudioSlider
                key={control.key}
                label={control.label}
                value={Number(values[control.key] ?? control.defaultValue)}
                min={control.min}
                max={control.max}
                step={control.step}
                defaultValue={control.defaultValue}
                unit={control.unit}
                onChange={(val) => updateValue(control.key, val)}
              />
            );
          }

          return (
            <StudioToggle
              key={control.key}
              label={control.label}
              checked={Boolean(values[control.key] ?? control.defaultValue)}
              onChange={(checked) => updateValue(control.key, checked)}
            />
          );
        })}

        <div className="flex gap-2 pt-1">
          <StudioButton
            label={isProcessing ? "Обработка..." : "Применить"}
            disabled={isProcessing || !activePhotoId}
            onClick={handleApply}
          />
          <StudioButton
            label="Сбросить"
            variant="secondary"
            disabled={isProcessing || !activePhotoId}
            onClick={handleResetToMeituDefaults}
          />
        </div>
      </StudioSection>

      <StudioSection title="Отладочный лог" defaultOpen={false}>
        <div className="flex max-h-60 cursor-text select-text flex-col gap-1 overflow-y-auto rounded-[6px] bg-[#111113] p-2 text-[11px] leading-4 text-white/70 tabular-nums">
          {logs.length === 0 ? (
            <span className="text-white/35">Ожидание действий...</span>
          ) : (
            logs.map((entry, idx) => (
              <div key={idx} className="break-all">
                {entry}
              </div>
            ))
          )}
        </div>
        <StudioButton
          label="Копировать лог"
          variant="secondary"
          disabled={logs.length === 0}
          onClick={() => navigator.clipboard.writeText(logs.join("\n"))}
        />
      </StudioSection>
    </aside>
  );
};
