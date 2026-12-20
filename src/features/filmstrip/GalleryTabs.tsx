import { type GalleryFolder,galleryPhotos } from "@features/photo-favorites/photoFavoritesModel";
import { StudioTab } from "@shared/ui";
import { Folder, FolderHeart, Wand2 } from "lucide-react";
import React, { useMemo } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const TABS: Array<{ id: GalleryFolder; label: string; icon: typeof Folder }> = [
  { id: "all", label: "Все фото", icon: Folder },
  { id: "favorites", label: "Понравившиеся", icon: FolderHeart },
  { id: "processed", label: "Обработано", icon: Wand2 },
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

  return (
    <div
      role="tablist"
      aria-label="Папки галереи"
      className="flex shrink-0 items-end gap-1 self-stretch border-b border-white/[0.12] pr-3"
    >
      {TABS.map(({ id, label, icon: Icon }) => (
        <StudioTab
          key={id}
          label={label}
          icon={Icon}
          count={counts[id]}
          active={folder === id}
          onClick={() => setFolder(id)}
        />
      ))}
    </div>
  );
};
