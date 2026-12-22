import assert from "node:assert/strict";
import {
  createDiagnostics,
  redactDiagnostic,
} from "../src/features/project-macros/projectDiagnostics.ts";

const history = [];
let release;
const batch = createDiagnostics(
  "project-fixture",
  "abc",
  "templates",
  2,
  4,
  (snapshot) => {
    history.push(snapshot);
    return history.length === 1
      ? new Promise((resolve) => {
          release = resolve;
        })
      : Promise.resolve();
  },
  1700000000000
);
batch.checkpoint();
batch.stage(0, 1, "template application");
batch.failure(
  "worker=0 stage=template application",
  "marker timeout C:\\Users\\Alex\\private photo.jpg; token=SECRET123"
);
Object.assign(batch.workers[0], { saved: 2, exported: 2, confirmed: 1 });
batch.checkpoint();
batch.workers[1].recovery = 1;
batch.failure("recovery", "device offline", "stopped");
for (let i = 0; i < 50; i++) batch.note("detail " + i);
batch.failure("cleanup failed", "offline", "finalization");
batch.finish(2, 1, true, 1234);
const report = batch.report();
assert.match(
  report,
  /worker_id=0 .*job=1 .*stage=template application .*completed=2 .*unconfirmed=1/
);
assert.match(report, /worker_id=1 .*recovery_ok=1/);
assert.match(report, /First error:.*marker timeout \[path\]; \[credential\]/);
assert.match(report, /Processing stopped: recovery: device offline/);
assert.match(report, /Earlier events omitted/);
assert.match(report, /Finalization error: cleanup failed: offline/);
assert.match(report, /Cancelled: saved=2\/4 errors=1 duration_ms=1234/);
assert.doesNotMatch(report, /Alex|private photo|SECRET123/);
assert.equal(history.length, 1);
assert.equal(await batch.flush(5), false);
const flushed = batch.flush(1000);
release();
assert.equal(await flushed, true);
await new Promise((resolve) => setImmediate(resolve));
assert.equal(history.length, 2);
assert.equal(history[1].report, report);
assert.ok(history[1].revision > history[0].revision);
assert.equal(history[1].runId, "project-fixture");
assert.equal(history[1].startedAtMs, 1700000000000);
assert.doesNotMatch(
  redactDiagnostic("https://example.test/a?token=x Bearer xyz other@example.test"),
  /example|Bearer xyz/
);

const writes = [];
const next = createDiagnostics("project-next", "def", "scenarios", 1, 1, (snapshot) => {
  writes.push(snapshot);
  return writes.length === 1 ? Promise.reject(new Error("disk")) : Promise.resolve();
});
next.checkpoint();
next.note("prepare=ok");
await new Promise((resolve) => setImmediate(resolve));
assert.equal(writes.length, 2);
assert.equal(await next.flush(10), true);
assert.doesNotMatch(next.report(), /marker timeout|device offline|Cancelled/);
