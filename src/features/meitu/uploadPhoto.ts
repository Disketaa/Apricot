import { MEITU_PRESETS } from "@features/meitu/meituModule";
import { openPhotoInMeitu, pickPhoto } from "@shared/lib/tauri";

import { useEditorStore } from "@/store/useEditorStore";

export async function uploadAndProcessPhoto(): Promise<void> {
  const { selectedPresetId, addLog, setPhotos, setProcessing, setProcessedPath } =
    useEditorStore.getState();

  const preset = MEITU_PRESETS.find((p) => p.id === selectedPresetId);
  if (!preset) {
    addLog("Сначала выберите пресет Meitu в правой панели");
    return;
  }

  addLog("Открытие диалога выбора фото...");
  try {
    const photo = await pickPhoto();
    if (!photo) {
      addLog("Выбор фото отменён");
      return;
    }
    addLog(`Выбрано фото: ${photo.name} (пресет: ${preset.label})`);
    setPhotos([photo]);
    setProcessing(true, { stage: "Отправка в Meitu...", percent: 5, etaSeconds: 18 });

    const res = await openPhotoInMeitu(photo.path, preset.values);
    res.logs.forEach((step) => addLog(step));
    if (res.processedPath) {
      setProcessedPath(photo.id, res.processedPath);
    }
  } catch (err) {
    addLog(`Ошибка: ${err instanceof Error ? err.message : String(err)}`);
  } finally {
    setProcessing(false);
  }
}
