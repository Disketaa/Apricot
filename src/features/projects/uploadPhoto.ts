import { importProjectPhotos, listProjects, pickPhotos } from "@shared/lib/tauri";

import { useEditorStore } from "@/store/useEditorStore";

export async function uploadPhoto(): Promise<void> {
  const {
    project,
    addLog,
    beginPhotoUpdate,
    finishPhotoUpdate,
    setPendingImportCount,
    syncProjectPhotos,
  } = useEditorStore.getState();
  if (!project || !beginPhotoUpdate()) return;

  try {
    addLog("Открытие диалога выбора фото...");
    const selected = await pickPhotos();
    if (selected.length === 0) {
      addLog("Выбор фото отменён");
      return;
    }

    setPendingImportCount(selected.length);
    try {
      const updated = await importProjectPhotos(project.id, selected);
      const imported = syncProjectPhotos(updated, true);
      addLog(`Добавлено фото: ${imported}`);
    } catch (error) {
      // The native importer may have saved earlier photos before a later file failed.
      const saved = await listProjects().catch(() => []);
      const updated = saved.find((item) => item.id === project.id);
      if (updated) syncProjectPhotos(updated, true);
      throw error;
    }
  } catch (error) {
    addLog(`Ошибка импорта: ${String(error)}`);
  } finally {
    finishPhotoUpdate();
  }
}
