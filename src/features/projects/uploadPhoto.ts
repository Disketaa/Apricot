import { importProjectPhotos, pickPhotos } from "@shared/lib/tauri";

import { useEditorStore } from "@/store/useEditorStore";

import { importPhotosInOrder } from "./importPhotosInOrder";

export async function uploadPhoto(): Promise<void> {
  const {
    project,
    addLog,
    beginPhotoUpdate,
    finishPhotoUpdate,
    setPendingImportCount,
    appendImportedPhotos,
  } = useEditorStore.getState();
  if (!project || !beginPhotoUpdate()) return;

  try {
    addLog("Открытие диалога выбора фото...");
    const selected = await pickPhotos();
    if (selected.length === 0) {
      addLog("Выбор фото отменён");
      return;
    }

    setPendingImportCount(selected.length, project.id);
    // Each native import generates its cached thumbnail on a blocking worker
    // and persists the project before returning. Publish only completed items.
    const imported = await importPhotosInOrder(
      selected,
      (photo) => importProjectPhotos(project.id, [photo]),
      (updated, remaining) => appendImportedPhotos(updated, remaining),
      (photo, error, remaining) => {
        setPendingImportCount(remaining, project.id);
        addLog(`Ошибка импорта ${photo.name}: ${String(error)}`);
      }
    );
    addLog(`Добавлено фото: ${imported}/${selected.length}`);
  } catch (error) {
    addLog(`Ошибка импорта: ${String(error)}`);
  } finally {
    finishPhotoUpdate();
  }
}
