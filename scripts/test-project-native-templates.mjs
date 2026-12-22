import assert from "node:assert/strict";
import { registerHooks } from "node:module";

const hooks = registerHooks({
  resolve(specifier, context, nextResolve) {
    for (const root of ["@shared/", "@features/"]) {
      if (specifier.startsWith(root)) {
        const folder = root === "@shared/" ? "src/shared" : "src/features";
        const url = new URL(`../${folder}/${specifier.slice(root.length)}.ts`, import.meta.url);
        return nextResolve(url.href, context);
      }
    }
    return nextResolve(specifier, context);
  },
});
const {
  appliedTemplateChainSignature,
  canApplyProjectTemplateChain,
  loadTemplateRecipes,
  saveTemplateRecipes,
  resolveProjectTemplateChain,
  withTemplateChain,
} = await import("../src/features/project-macros/projectTemplateModel.ts");
const { indexFavoriteRecipes } =
  await import("../src/features/photo-favorites/photoFavoritesModel.ts");
hooks.deregister();

const values = new Map();
const storage = {
  getItem: (key) => values.get(key) ?? null,
  setItem: (key, value) => values.set(key, value),
};
const first = { id: "milk", meituName: "Молочный тон" };
const second = { id: "test", meituName: "тест" };
storage.setItem("apricot:meitu-template-bindings", JSON.stringify([first, second]));
const savedLegacy = JSON.stringify({ photo: [{ id: "legacy" }] });
storage.setItem("apricot:project-macros:p", savedLegacy);
const before = { photoId: "photo", version: 1, modules: {}, macroChain: [{ id: "legacy" }] };
const recipe = withTemplateChain("photo", before, [first, second]);
saveTemplateRecipes("p", { photo: recipe }, storage);
assert.equal(storage.getItem("apricot:project-macros:p"), savedLegacy);
const restored = loadTemplateRecipes("p", ["photo"], { photo: before }, storage);
assert.deepEqual(restored.photo.macroChain, before.macroChain);
assert.deepEqual(restored.photo.templateChain, [first, second]);
assert.deepEqual(
  indexFavoriteRecipes([{ id: "photo", liked: false }], {
    photo: withTemplateChain("photo", undefined, [first]),
  }).photo.templateChain,
  [first]
);
assert.deepEqual(resolveProjectTemplateChain([first, second], storage), [first, second]);
assert.throws(() => resolveProjectTemplateChain([first, first], storage));
assert.throws(() => resolveProjectTemplateChain([{ ...first, meituName: "renamed" }], storage));
assert.throws(() => resolveProjectTemplateChain([{ ...first, id: "missing" }], storage));

const ordered = appliedTemplateChainSignature([first, second]);
const reversed = appliedTemplateChainSignature([second, first]);
assert.notEqual(ordered, reversed);
assert.equal(
  ordered,
  appliedTemplateChainSignature([{ ...first, appearance: { color: "red", icon: "other" } }, second])
);
assert.equal(
  canApplyProjectTemplateChain({ processedPath: "after.jpg", appliedSignature: ordered }, ordered),
  false
);
assert.equal(
  canApplyProjectTemplateChain({ processedPath: "after.jpg", appliedSignature: reversed }, ordered),
  true
);
assert.equal(
  canApplyProjectTemplateChain({ processedPath: "after.jpg", appliedSignature: "legacy" }, ordered),
  true
);
assert.equal(canApplyProjectTemplateChain({ appliedSignature: ordered }, ordered), true);
saveTemplateRecipes("p", { photo: withTemplateChain("photo", before, []) }, storage);
assert.deepEqual(loadTemplateRecipes("p", ["photo"], { photo: before }, storage), {
  photo: before,
});
assert.equal(storage.getItem("apricot:project-macros:p"), savedLegacy);
storage.setItem("apricot:project-native-templates:p", "corrupt");
assert.throws(() => saveTemplateRecipes("p", { photo: recipe }, storage));
assert.equal(storage.getItem("apricot:project-native-templates:p"), "corrupt");
console.log(
  "Project native template persistence, ordered identity and legacy compatibility passed"
);
