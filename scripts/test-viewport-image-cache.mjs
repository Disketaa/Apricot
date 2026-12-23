import assert from "node:assert/strict";
import { ViewportImageCache } from "../src/features/viewport/viewportImageCache.ts";

const created = [];
let maxSpeculative = 0;
let working = 0;
class TestImage {
  src = "";
  fetchPriority = "auto";
  aborted = false;
  decode() {
    created.push(this);
    const low = this.fetchPriority === "low";
    if (low) maxSpeculative = Math.max(maxSpeculative, ++working);
    return new Promise((resolve, reject) => {
      this.resolve = resolve;
      this.reject = reject;
    }).finally(() => {
      if (low) working--;
    });
  }
  removeAttribute(name) {
    assert.equal(name, "src");
    this.aborted = true;
    // A real backend can still settle the old request after eviction.
  }
}
globalThis.Image = TestImage;
const tick = () => new Promise((resolve) => setImmediate(resolve));
const cache = new ViewportImageCache();

const a = cache.load("a", "high");
assert.equal(cache.ready("a"), undefined);
created[0].resolve();
assert.equal(await a, cache.ready("a"));
cache.warm(["a", "b", "c"]);
assert.deepEqual(
  created.map((i) => i.src),
  ["a", "b"]
);
const b = cache.load("b", "high");
assert.equal(created[1].fetchPriority, "high");
assert.equal(created.length, 2);
created[1].resolve();
await b;
await tick();
assert.equal(created[2].src, "c");
cache.keep(["a", "b", "d"]);
assert.equal(created[2].aborted, true);
cache.warm(["d", "e"]);
cache.warm(["d"]);
created[2].reject(new Error("evicted"));
await tick();
assert.deepEqual(
  created.map((i) => i.src),
  ["a", "b", "c", "d"]
);
created[3].resolve();
await tick();
assert.equal(maxSpeculative, 1);
assert.equal(cache.ready("c"), undefined);

cache.keep(["d"]);
assert.equal(cache.ready("a"), undefined);
const old = cache.load("a", "high");
cache.keep([]);
const current = cache.load("a", "high");
created[4].reject(new Error("old generation"));
await assert.rejects(old);
assert.equal(cache.load("a", "high"), current);
created[5].resolve();
assert.equal(await current, created[5]);
assert.equal(cache.ready("a"), created[5]);

const broken = cache.load("bad", "high");
created[6].reject(new Error("corrupt"));
await assert.rejects(broken);
assert.equal(cache.ready("bad"), undefined);
cache.keep([]);
assert.equal(cache.ready("a"), undefined);
cache.warm(["suspended"]);
const suspended = created.at(-1);
cache.keep([]);
cache.warm(["next"]);
await tick();
assert.equal(created.at(-1).src, "next");
created.at(-1).resolve();
suspended.resolve();
await tick();
assert.equal(cache.ready("suspended"), undefined);
assert.equal(cache.ready("next"), created.at(-1));
console.log(
  "Viewport image cache: decode, deduplication, eviction, stale completion and serial neighbouring loads passed."
);
