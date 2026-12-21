import assert from "node:assert/strict";

import {
  readMeituTemplateBindings,
  registerMeituTemplate,
} from "../src/features/meitu-templates/templateBindings.ts";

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

console.log("Meitu template bindings: OK");
