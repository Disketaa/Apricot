import assert from "node:assert/strict";
import {
  galleryTabDragStarted,
  galleryTabDropIndex,
  galleryTabDropOrder,
  galleryTabMagneticOffset,
  galleryTabMove,
  galleryTabSpring,
  loadGalleryTabOrder,
  saveGalleryTabOrder,
} from "../src/features/filmstrip/galleryTabOrder.ts";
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

const defaults = ["all", "unprocessed", "processed", "favorites"];
const prefs = new Map();
const storage = {
  getItem: (key) => prefs.get(key) ?? null,
  setItem: (key, value) => prefs.set(key, value),
};
assert.deepEqual(loadGalleryTabOrder(storage), defaults);
const reordered = galleryTabMove(defaults, 3, 0);
saveGalleryTabOrder(reordered, storage);
assert.deepEqual(loadGalleryTabOrder(storage), ["favorites", "all", "unprocessed", "processed"]);
const [pref] = prefs.keys();
prefs.set(pref, '["processed","old","processed","all",false]');
assert.deepEqual(loadGalleryTabOrder(storage), ["processed", "all", "unprocessed", "favorites"]);
prefs.set(pref, "{broken");
assert.deepEqual(loadGalleryTabOrder(storage), defaults);
assert.deepEqual(
  loadGalleryTabOrder({
    getItem() {
      throw new Error("disabled");
    },
  }),
  defaults
);

assert.equal(galleryTabDragStarted(4, 0), false);
assert.equal(galleryTabDragStarted(7, 9), false);
assert.equal(galleryTabDragStarted(8, 2), true);
assert.equal(galleryTabDropOrder(defaults, 0, 3, false), null);
assert.equal(galleryTabDropOrder(defaults, 0, 0, true), null);
assert.deepEqual(galleryTabDropOrder(defaults, 0, 3, true), [
  "unprocessed",
  "processed",
  "favorites",
  "all",
]);
assert.equal(galleryTabDropIndex([30, 95, 188, 276], 180, 0), 2);
assert.equal(galleryTabDropIndex([30, 95, 188, 276], 143, 1), 1);
assert.ok(galleryTabMagneticOffset(90, 100) > 90);
assert.equal(galleryTabMagneticOffset(0, 100), 0);

const measuredLeft = [0, 64, 150, 276];
const measuredWidths = [60, 82, 122, 76];
const moving = 2;
const minX = measuredLeft[0] - measuredLeft[moving];
const maxX =
  measuredLeft.at(-1) + measuredWidths.at(-1) - measuredWidths[moving] - measuredLeft[moving];
const farLeft = galleryTabMagneticOffset(-10000, minX, minX, maxX);
const farRight = galleryTabMagneticOffset(10000, maxX, minX, maxX);
const nearRight = galleryTabMagneticOffset(maxX + 4, maxX, minX, maxX);
const middleRight = galleryTabMagneticOffset(maxX + 8, maxX, minX, maxX);
assert.ok(farLeft < minX && farLeft >= minX - 10);
assert.ok(farRight > maxX && farRight <= maxX + 10);
assert.ok(galleryTabMagneticOffset(10000, maxX - 10, minX, maxX) <= maxX + 10);
assert.ok(galleryTabMagneticOffset(-10000, minX + 10, minX, maxX) >= minX - 10);
assert.ok(middleRight - nearRight < nearRight - maxX);
assert.equal(galleryTabDropIndex([30, 95, 188, 276], -10000, 2), 0);
assert.equal(galleryTabDropIndex([30, 95, 188, 276], 10000, 2), 3);
const released = galleryTabSpring(farRight, maxX).map(({ transform }) =>
  Number(transform.slice("translateX(".length, -"px)".length))
);
assert.equal(released.at(-1), maxX);
assert.ok(
  released.every(
    (sample, index) => sample >= maxX && (index === 0 || sample <= released[index - 1])
  )
);
assert.ok(
  galleryTabSpring(maxX, minX).every(({ transform }) => {
    const value = Number(transform.slice("translateX(".length, -"px)".length));
    return value >= minX && value <= maxX;
  })
);
const samples = galleryTabSpring(-63, 0).map(({ transform }) =>
  Number(transform.slice("translateX(".length, -"px)".length))
);
assert.equal(samples[0], -63);
assert.equal(samples.at(-1), 0);
assert.ok(samples.every((sample, index) => index === 0 || sample >= samples[index - 1]));
const activeFolder = "favorites";
assert.deepEqual(
  galleryPhotos(photos, activeFolder).map((item) => item.id),
  galleryPhotos(photos, reordered[0]).map((item) => item.id)
);
console.log("Gallery tab order, gesture, persistence and spring tests passed");
