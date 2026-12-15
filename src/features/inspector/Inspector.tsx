import { meituModule } from "@features/meitu/meituModule";
import { applyMeituAuto } from "@shared/lib/tauri";
import { StudioButton, StudioSection, StudioSlider, StudioToggle } from "@shared/ui";
import React, { useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

export const Inspector: React.FC = () => {
  const [values, setValues] = useState<Record<string, number | boolean | string>>(
    meituModule.defaultValues
  );
  const [isApplying, setIsApplying] = useState(false);
  const logs = useEditorStore((state) => state.logs);
  const addLog = useEditorStore((state) => state.addLog);
  const calibrationTarget = useEditorStore((state) => state.calibrationTarget);
  const setCalibrationTarget = useEditorStore((state) => state.setCalibrationTarget);
  const retouchCoords = useEditorStore((state) => state.retouchCoords);

  const updateValue = (key: string, value: number | boolean | string) => {
    setValues((prev) => ({ ...prev, [key]: value }));
  };

  const handleApply = async () => {
    setIsApplying(true);
    addLog("Применение параметров Meitu...");
    try {
      const steps = await applyMeituAuto({
        face: Number(values.face ?? 100),
        looks: Number(values.looks ?? 50),
        concealer: Number(values.concealer ?? 100),
        texture: Number(values.texture ?? 100),
        filter: Number(values.filter ?? 50),
      });
      steps.forEach((step) => addLog(step));
    } catch (err) {
      addLog(`Ошибка применения: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setIsApplying(false);
    }
  };

  return (
    <aside className="flex h-full w-[280px] shrink-0 flex-col overflow-y-auto border-l border-white/[0.08] bg-[#1C1C1E]">
      <StudioSection title={meituModule.name}>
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

        <div className="pt-1">
          <StudioButton
            label={isApplying ? "Применение..." : "Применить"}
            disabled={isApplying}
            onClick={handleApply}
          />
        </div>
      </StudioSection>

      <StudioSection title="Отладочный лог" defaultOpen={true}>
        <div className="flex max-h-60 select-text cursor-text flex-col gap-1 overflow-y-auto rounded-[6px] bg-[#111113] p-2 text-[11px] leading-4 text-white/70 tabular-nums">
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
          disabled={logs.length === 0}
          onClick={() => navigator.clipboard.writeText(logs.join("\n"))}
        />
      </StudioSection>

      <StudioSection title="Dev · Калибровка" defaultOpen={false}>
        <div className="text-[11px] text-white/60 tabular-nums">
          Ретушь: ({retouchCoords.rx.toFixed(4)}, {retouchCoords.ry.toFixed(4)})
        </div>
        <StudioButton
          label={calibrationTarget ? "Кликните по кнопке на фото..." : "Записать клик: Ретушь"}
          onClick={() => setCalibrationTarget(calibrationTarget ? null : "retouch")}
        />
      </StudioSection>
    </aside>
  );
};
