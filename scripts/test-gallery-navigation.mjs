import assert from "node:assert/strict";
import { projectUndoSelection } from "../src/features/filmstrip/projectUndoSelection.ts";
import {
  galleryPhotos,
  nextGalleryIndex,
  prevGalleryIndex,
  reconcileGallerySelection,
} from "../src/features/photo-favorites/photoFavoritesModel.ts";

const photo = (id, extra = {}) => ({
  id,
  name: id,
  path: `${id}.jpg`,
  width: 100,
  height: 100,
  ...extra,
});
const photos = [
  photo("a", { processedPath: "a.out.jpg", liked: true }),
  photo("b"),
  photo("c", { processedPath: "c.out.jpg" }),
  photo("d", { liked: true }),
];

// processed folder shows only photos with a valid saved processed result
assert.deepEqual(
  galleryPhotos(photos, "processed").map((p) => p.id),
  ["a", "c"]
);
assert.deepEqual(
  galleryPhotos(photos, "unprocessed").map((p) => p.id),
  ["b", "d"]
);

// existing folders keep their behavior
assert.deepEqual(
  galleryPhotos(photos, "all").map((p) => p.id),
  ["a", "b", "c", "d"]
);
assert.deepEqual(
  galleryPhotos(photos, "favorites").map((p) => p.id),
  ["a", "d"]
);

// reactive: processing a photo (setProcessedPath) adds it to the processed tab
const afterProcess = photos.map((p) => (p.id === "b" ? { ...p, processedPath: "b.out.jpg" } : p));
assert.deepEqual(
  galleryPhotos(afterProcess, "processed").map((p) => p.id),
  ["a", "b", "c"]
);
assert.deepEqual(galleryPhotos(afterProcess, "unprocessed").map((p) => p.id), ["d"]);

// reactive: restoring originals clears processedPath and removes the photo from the tab
const afterRestore = photos.map((p) => (p.id === "a" ? { ...p, processedPath: undefined } : p));
assert.deepEqual(
  galleryPhotos(afterRestore, "processed").map((p) => p.id),
  ["c"]
);
assert.deepEqual(
  galleryPhotos(afterRestore, "unprocessed").map((p) => p.id),
  ["a", "b", "d"]
);

// selection validity: switching to a folder keeps only visible selection
const selection = {
  activePhotoId: "c",
  selectionAnchorId: "c",
  selectedPhotoIds: ["b", "c", "d"],
};
assert.deepEqual(reconcileGallerySelection(photos, "processed", selection), {
  activePhotoId: "c",
  selectionAnchorId: "c",
  selectedPhotoIds: ["c"],
});

// selection validity: active photo outside the folder falls back to the first visible photo
assert.deepEqual(reconcileGallerySelection(afterRestore, "processed", selection), {
  activePhotoId: "c",
  selectionAnchorId: "c",
  selectedPhotoIds: ["c"],
});

// empty gallery yields null selection
assert.deepEqual(reconcileGallerySelection([], "processed", selection), {
  activePhotoId: null,
  selectionAnchorId: null,
  selectedPhotoIds: [],
});

// cyclic navigation: next from the last photo selects the first
assert.equal(nextGalleryIndex(2, 3), 0);
// next past the end wraps; unknown active selects the first
assert.equal(nextGalleryIndex(0, 3), 1);
assert.equal(nextGalleryIndex(-1, 3), 0);
// previous from the first photo selects the last
assert.equal(prevGalleryIndex(0, 3), 2);
// unknown active selects the last
assert.equal(prevGalleryIndex(-1, 3), 2);
assert.equal(prevGalleryIndex(2, 3), 1);

// single-photo gallery stays on the same photo in both directions
assert.equal(nextGalleryIndex(0, 1), 0);
assert.equal(prevGalleryIndex(0, 1), 0);

console.log("gallery navigation tests passed");

const undoPhotos = [
  photo("one", { processedPath: "one.out.jpg", undoCount: 2 }),
  photo("two", { processedPath: "two.out.jpg", undoCount: 2 }),
  photo("legacy", { processedPath: "legacy.out.jpg" }),
  photo("original"),
];
assert.equal(projectUndoSelection(undoPhotos, ["one", "two"]).count, 2);
assert.equal(projectUndoSelection(undoPhotos, ["one", "legacy"]).count, null);
assert.equal(projectUndoSelection(undoPhotos, ["one", "missing"]).count, null);
assert.equal(projectUndoSelection(undoPhotos, ["legacy"]).count, 1);
assert.equal(projectUndoSelection(undoPhotos, ["original"]).count, 0);
assert.deepEqual(
  projectUndoSelection(undoPhotos, ["one", "two"]).photos.map(({ id }) => id),
  ["one", "two"]
);

await import("./test-manual-meitu-ipc.mjs");
