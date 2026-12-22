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
assert.deepEqual(
  galleryPhotos(afterProcess, "unprocessed").map((p) => p.id),
  ["d"]
);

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

// A native import publishes each durable result before invoking the next file.
const { importPhotosInOrder } = await import("../src/features/projects/importPhotosInOrder.ts");
const events = [];
let releaseFirst;
const firstPending = new Promise((resolve) => {
  releaseFirst = resolve;
});
const importing = importPhotosInOrder(
  ["first", "broken", "last"],
  async (input) => {
    events.push(["start", input]);
    if (input === "first") await firstPending;
    if (input === "broken") throw new Error("invalid image");
    return input;
  },
  (result, remaining) => events.push(["ready", result, remaining]),
  (input, _error, remaining) => events.push(["error", input, remaining])
);
assert.deepEqual(events, [["start", "first"]]);
releaseFirst();
assert.equal(await importing, 2);
assert.deepEqual(events, [
  ["start", "first"],
  ["ready", "first", 2],
  ["start", "broken"],
  ["error", "broken", 1],
  ["start", "last"],
  ["ready", "last", 0],
]);

// Exercise the real editor store without loading unrelated macro storage.
const { registerHooks } = await import("node:module");
const hook = registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier === "@features/photo-favorites/photoFavoritesModel") {
      return nextResolve(
        new URL("../src/features/photo-favorites/photoFavoritesModel.ts", import.meta.url).href,
        context
      );
    }
    const mock = {
      "@features/project-macros/projectMacroModel":
        "export const EMPTY_MACRO_CHAIN=[]; export const duplicateMacro=()=>{}; export const loadMacroRecipes=()=>({}); export const saveMacroRecipes=()=>{}; export const withMacroChain=()=>{};",
      "@features/project-macros/projectTemplateModel":
        "export const EMPTY_TEMPLATE_CHAIN=[]; export const loadTemplateRecipes=(_id,_ids,recipes)=>recipes; export const saveTemplateRecipes=()=>{}; export const withTemplateChain=()=>{};",
    }[specifier];
    if (mock)
      return { url: "data:text/javascript," + encodeURIComponent(mock), shortCircuit: true };
    return nextResolve(specifier, context);
  },
});
const { useEditorStore } = await import("../src/store/useEditorStore.ts");
hook.deregister();
const store = useEditorStore.getState();
const empty = { id: "import", name: "Import", modifiedAt: 1, photos: [] };
const other = { id: "other", name: "Other", modifiedAt: 1, photos: [photo("other")] };
const importedFirst = photo("first");
const importedLast = photo("last");
store.setProject(empty);
assert.equal(store.beginPhotoUpdate(), true);
store.setPendingImportCount(3, empty.id);
store.appendImportedPhotos({ ...empty, modifiedAt: 2, photos: [importedFirst] }, 2);
assert.equal(useEditorStore.getState().activePhotoId, "first");
assert.equal(useEditorStore.getState().photos[0], importedFirst);
assert.equal(useEditorStore.getState().pendingImportCount, 2);
store.setProject(other);
store.setPendingImportCount(1, empty.id);
const final = { ...empty, modifiedAt: 3, photos: [importedFirst, importedLast] };
store.appendImportedPhotos(final, 0);
assert.equal(useEditorStore.getState().activePhotoId, "other");
assert.deepEqual(useEditorStore.getState().photos, other.photos);
store.finishPhotoUpdate();
store.setProject(empty);
assert.deepEqual(useEditorStore.getState().photos, final.photos);
// Additional items must keep the active selection and existing photo identity.
assert.equal(store.beginPhotoUpdate(), true);
store.setPendingImportCount(1, empty.id);
store.selectPhoto("last", "single");
store.appendImportedPhotos(
  { ...final, modifiedAt: 4, photos: [photo("first"), photo("last"), photo("next")] },
  0
);
assert.equal(useEditorStore.getState().activePhotoId, "last");
assert.equal(useEditorStore.getState().photos[0], importedFirst);
assert.deepEqual(useEditorStore.getState().selectedPhotoIds, ["last"]);
store.finishPhotoUpdate();
console.log("incremental project import tests passed");
