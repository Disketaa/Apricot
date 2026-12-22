import { type GalleryFolder, galleryPhotos } from "@features/photo-favorites/photoFavoritesModel";
import { StudioTab } from "@shared/ui";
import { Folder, FolderHeart, Image, Wand2 } from "lucide-react";
import React, { useEffect, useMemo } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const TABS: Array<{ id: GalleryFolder; label: string; icon: typeof Folder }> = [
  { id: "all", label: "Фото", icon: Folder },
  { id: "unprocessed", label: "Необработано", icon: Image },
  { id: "processed", label: "Обработано", icon: Wand2 },
  { id: "favorites", label: "Лучшие", icon: FolderHeart },
];

export const GalleryTabs: React.FC = () => {
  const folder = useEditorStore((state) => state.galleryFolder);
  const setFolder = useEditorStore((state) => state.setGalleryFolder);
  const photos = useEditorStore((state) => state.photos);
  const counts = useMemo(
    () =>
      Object.fromEntries(TABS.map(({ id }) => [id, galleryPhotos(photos, id).length])) as Record<
        GalleryFolder,
        number
      >,
    [photos]
  );

  useEffect(() => {
    if (folder !== "all" && counts[folder] === 0) setFolder("all");
  }, [folder, counts, setFolder]);

  return (
    <div
      role="tablist"
      aria-label="Папки галереи"
      className="ml-2 flex max-w-full shrink-0 items-end gap-1 self-start overflow-visible"
    >
      {TABS.map(({ id, label, icon: Icon }) => (
        <StudioTab
          key={id}
          label={label}
          icon={Icon}
          count={counts[id]}
          active={folder === id}
          disabled={id !== "all" && counts[id] === 0}
          onClick={() => setFolder(id)}
        />
      ))}
    </div>
  );
};
