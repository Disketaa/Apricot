import { MEITU_PRESETS } from "@features/meitu/meituModule";
import {
  importProjectPhotos,
  openPhotoInMeitu,
  pickPhotos,
  saveProjectResult,
  stopMeitu,
} from "@shared/lib/tauri";

import { useEditorStore } from "@/store/useEditorStore";

export async function uploadAndProcessPhoto(): Promise<void> {
  const {
    selectedPresetId,
    addLog,
    setPhotos,
    setProcessing,
    setProcessedPath,
    project,
    isProcessing,
  } = useEditorStore.getState();

  if (!project || isProcessing) return;
  const preset = MEITU_PRESETS.find((p) => p.id === selectedPresetId);
  if (!preset) {
    addLog("Сначала выберите пресет Meitu в правой панели");
    return;
  }

  addLog("Открытие диалога выбора фото...");
  setProcessing(true);
  try {
    const selected = await pickPhotos();
    if (selected.length === 0) {
      addLog("Выбор фото отменён");
      return;
    }

    const updated = await importProjectPhotos(project.id, selected);
    const photos = updated.photos.slice(-selected.length);
    const label = photos.length === 1 ? photos[0].name : `${photos.length} шт.`;
    addLog(`Выбрано фото: ${label} (пресет: ${preset.label})`);
    setPhotos(updated.photos);
    useEditorStore.getState().setActivePhotoId(photos[0].id);

    for (let i = 0; i < photos.length; i += 1) {
      const photo = photos[i];
      const batch = photos.length > 1 ? { current: i + 1, total: photos.length } : null;
      if (batch) {
        addLog(`Обработка [${batch.current}/${batch.total}]: ${photo.name}`);
      }
      setProcessing(
        true,
        { stage: "Отправка в Meitu...", percent: 5, etaSeconds: 18 },
        photo.id,
        batch
      );

      try {
        const res = await openPhotoInMeitu(photo.path, preset.values);
        res.logs.forEach((step) => addLog(step));
        if (res.processedPath) {
          const saved = await saveProjectResult(project.id, photo.id, res.processedPath);
          const result = saved.photos.find((item) => item.id === photo.id);
          if (result?.processedPath) setProcessedPath(photo.id, result.processedPath);
        }
      } catch (err) {
        addLog(`Ошибка (${photo.name}): ${err instanceof Error ? err.message : String(err)}`);
      }
    }
  } catch (err) {
    addLog(`Ошибка: ${err instanceof Error ? err.message : String(err)}`);
  } finally {
    try {
      await stopMeitu();
    } catch (error) {
      addLog(`Не удалось закрыть Meitu: ${String(error)}`);
    }
    setProcessing(false, null, null, null);
  }
}
