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

const { readMeituTemplateBindings, registerMeituTemplate, updateMeituTemplateAppearance } =
  await import("../src/features/meitu-templates/templateBindings.ts");
hooks.deregister();

let stored = null;
const storage = {
  getItem: () => stored,
  setItem: (_, value) => (stored = value),
};

assert.deepEqual(readMeituTemplateBindings(storage), []);
assert.throws(() => registerMeituTemplate(" ", storage), /полное имя/);

const [milk] = registerMeituTemplate("Молочный тон", storage);
assert.equal(milk.meituName, "Молочный тон");
assert.ok(milk.id);
assert.deepEqual(readMeituTemplateBindings(storage), [milk]);
assert.throws(() => registerMeituTemplate(milk.meituName, storage), /уже привязан/);
assert.deepEqual(readMeituTemplateBindings(storage), [milk]);

const [unchanged, test] = registerMeituTemplate("тест", storage);
assert.deepEqual(unchanged, milk);
assert.notEqual(milk.id, test.id);
assert.equal(test.meituName, "тест");
assert.deepEqual(readMeituTemplateBindings(storage), [milk, test]);

const exact = "  Сохранённое имя 🧡 ";
assert.equal(registerMeituTemplate(exact, storage).at(-1).meituName, exact);

const valid = stored;
assert.throws(
  () =>
    registerMeituTemplate("Не сохранён", {
      getItem: storage.getItem,
      setItem: () => {
        throw new Error("storage full");
      },
    }),
  /storage full/
);
assert.equal(stored, valid);

for (const invalid of ["{broken", "{}", JSON.stringify([milk, milk])]) {
  stored = invalid;
  assert.throws(() => registerMeituTemplate("Новый", storage), /прочитать список/);
  assert.equal(stored, invalid);
}

stored = JSON.stringify([
  { id: milk.id, meituName: milk.meituName, appearance: { color: "nope", icon: "wand" } },
]);
assert.throws(() => readMeituTemplateBindings(storage), /прочитать список/);

stored = JSON.stringify([
  { id: milk.id, meituName: milk.meituName, appearance: { color: "rose", icon: "star" } },
]);
assert.deepEqual(readMeituTemplateBindings(storage), [
  { id: milk.id, meituName: milk.meituName, appearance: { color: "rose", icon: "star" } },
]);

const appearance = { color: "lavender", icon: "gem" };
const now = Date.now;
const modifiedAt = milk.modifiedAt + 1000;
Date.now = () => modifiedAt;
try {
  const [withAppearance] = updateMeituTemplateAppearance(milk.id, appearance, storage);
  assert.deepEqual(withAppearance, { ...milk, appearance, modifiedAt });
  assert.deepEqual(readMeituTemplateBindings(storage), [{ ...milk, appearance, modifiedAt }]);
  assert.throws(() => updateMeituTemplateAppearance("missing", appearance, storage), /не найдена/);
  assert.deepEqual(JSON.parse(stored), [{ ...milk, appearance, modifiedAt }]);

  stored = JSON.stringify([{ id: milk.id, meituName: milk.meituName }]);
  assert.deepEqual(updateMeituTemplateAppearance(milk.id, appearance, storage), [
    { ...milk, appearance, modifiedAt },
  ]);
} finally {
  Date.now = now;
}

console.log("Meitu template bindings: OK");

await import("./test-project-native-templates.mjs");
