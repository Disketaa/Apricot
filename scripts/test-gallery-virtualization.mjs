import assert from "node:assert/strict";
import {
  GALLERY_TILE,
  galleryAnchor,
  galleryAnchoredOffset,
  galleryColumns,
  galleryLine,
  galleryLineCount,
  galleryScrollThumb,
  galleryTilePosition,
  galleryTilesInArea,
} from "../src/features/filmstrip/galleryGridLayout.ts";
import { createThumbnailQueue } from "../src/features/filmstrip/thumbnailQueue.ts";

const columns = galleryColumns(960, 152);
assert.equal(galleryColumns(960, 151), 0);
assert.equal(columns, 12);
assert.equal(galleryColumns(68, 152), 1);
assert.deepEqual(galleryTilePosition(12, columns), { x: 0, y: 80 });
assert.deepEqual(galleryTilePosition(12, 0), { x: 960, y: 0 });
assert.equal(galleryLineCount(1000, columns), 84);
assert.deepEqual(galleryTilesInArea(1000, columns, 67, 65, 153, 89), [0, 1, 12, 13]);
assert.deepEqual(galleryTilesInArea(1000, columns, 72, 0, 80, 72), []);
assert.deepEqual(galleryTilesInArea(13, columns, 0, 80, 960, 152), [12]);
assert.deepEqual(galleryTilesInArea(1000, 0, 800, 0, 873, 72), [10]);
assert.equal(galleryScrollThumb(0, 150, 72), null);
assert.equal(galleryScrollThumb(0, 150, 150), null);
const endThumb = galleryScrollThumb(900, 100, 1000);
assert.equal(endThumb.length + endThumb.position, 100);
for (const index of [0, 11, 12, 123, 599, 999]) {
  const horizontalSize = 960;
  const verticalSize = 232;
  const horizontalOffset = Math.min(index * 80, 1000 * 80 - 8 - horizontalSize);
  const oldAnchor = galleryAnchor(0, horizontalOffset, horizontalSize, index);
  const verticalOffset = galleryAnchoredOffset(oldAnchor, columns, 1000, verticalSize);
  const top = galleryLine(index, columns) * 80;
  assert.ok(top >= verticalOffset && top + GALLERY_TILE <= verticalOffset + verticalSize);
  const newAnchor = galleryAnchor(columns, verticalOffset, verticalSize, index);
  const restored = galleryAnchoredOffset(newAnchor, 0, 1000, horizontalSize);
  assert.ok(index * 80 >= restored && index * 80 + GALLERY_TILE <= restored + horizontalSize);
}

const flush = () => new Promise((resolve) => setImmediate(resolve));
const reads = [];
const released = [];
const resolved = new Map();
let sequence = 0;
const subscribe = createThumbnailQueue({
  concurrency: 3,
  entryLimit: 160,
  byteLimit: 12 * 1024 * 1024,
  createUrl: () => `url-${++sequence}`,
  revokeUrl: (url) => released.push(url),
});
const gate = (key) => () => {
  reads.push(key);
  return new Promise((resolve) => resolved.set(key, resolve));
};
const detach = [];
const urls = new Map();
for (let index = 0; index < 60; index++) {
  detach.push(
    subscribe(
      String(index),
      gate(String(index)),
      (url) => urls.set(index, url),
      () => (index === 22 ? 2 : index >= 20 ? 1 : 0)
    )
  );
}
const extra22 = subscribe("22", gate("unexpected duplicate"), (url) => urls.set("same", url));
await flush();
assert.deepEqual(reads, ["22", "20", "21"]);
for (let index = 0; index < 20; index++) detach[index]();
while (reads.length < 40) {
  for (const resolve of resolved.values()) resolve(new ArrayBuffer(8));
  await flush();
}
for (const resolve of resolved.values()) resolve(new ArrayBuffer(8));
await flush();
assert.equal(urls.get(22), urls.get("same"));
assert.equal(reads.length, 40);
assert.ok(!reads.includes("unexpected duplicate"));
for (const release of detach.slice(20)) release();
extra22();
for (let index = 20; index < 60; index++) {
  const release = subscribe(String(index), gate("unexpected warm read"), (url) => {
    assert.equal(url, urls.get(index));
  });
  release();
}
await flush();
assert.equal(reads.length, 40);
assert.deepEqual(released, []);

const evictions = [];
let last;
const small = createThumbnailQueue({
  concurrency: 1,
  entryLimit: 2,
  byteLimit: 8,
  createUrl: () => `url-${++sequence}`,
  revokeUrl: (url) => evictions.push(url),
});
const one = small(
  "one",
  async () => new ArrayBuffer(5),
  (url) => (last = url)
);
await flush();
const firstUrl = last;
const two = small(
  "two",
  async () => new ArrayBuffer(5),
  (url) => (last = url)
);
await flush();
two();
assert.ok(!evictions.includes(firstUrl), "mounted URL must stay alive");
one();
assert.equal(evictions.length, 1);
const reused = small("one", gate("unexpected retained read"), (url) => assert.equal(url, firstUrl));
reused();
const failed = [];
const stop = small(
  "error",
  async () => {
    throw new Error("no thumbnail");
  },
  (url) => failed.push(url)
);
await flush();
assert.deepEqual(failed, [null]);
stop();
const retry = small(
  "error",
  async () => new ArrayBuffer(1),
  (url) => failed.push(url)
);
await flush();
assert.equal(typeof failed[1], "string");
retry();
console.log(
  "Gallery virtualization: row thresholds, hit testing, anchor/scrollbar, bounded priority IPC, cancellation, warm reuse, URL lifetimes and error retry passed."
);
