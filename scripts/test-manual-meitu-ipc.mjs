import assert from "node:assert/strict";
import { registerHooks } from "node:module";

const key = Symbol.for("apricot.test.projectManualMeituIpc");
const calls = [];
globalThis[key] = async (command, args) => {
  calls.push({ command, args });
  if (command === "get_project_manual_meitu_session") return null;
  if (command === "project_manual_meitu_is_open") return true;
  if (command === "save_project_manual_meitu") return { id: args.request.projectId, photos: [] };
};

const hook = registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier === "@tauri-apps/api/core") {
      const body =
        'export const Channel = class {}; export const invoke = globalThis[Symbol.for("apricot.test.projectManualMeituIpc")];';
      return { url: "data:text/javascript," + encodeURIComponent(body), shortCircuit: true };
    }
    if (specifier === "@tauri-apps/api/event") {
      return {
        url:
          "data:text/javascript," +
          encodeURIComponent("export const listen = async () => () => {};"),
        shortCircuit: true,
      };
    }
    return nextResolve(specifier, context);
  },
});
const {
  closeProjectManualMeitu,
  getProjectManualMeituSession,
  openProjectManualMeitu,
  projectManualMeituIsOpen,
  saveProjectManualMeitu,
} = await import("../src/shared/lib/tauri.ts");
hook.deregister();
delete globalThis[key];

const request = {
  sessionId: "00112233-4455-6677-8899-aabbccddeeff",
  projectId: "project",
  photoId: "photo",
};
assert.equal(await getProjectManualMeituSession(), null);
assert.deepEqual(calls.shift(), { command: "get_project_manual_meitu_session", args: undefined });
await openProjectManualMeitu(request);
assert.equal(await projectManualMeituIsOpen(request), true);
assert.deepEqual(await saveProjectManualMeitu(request), { id: "project", photos: [] });
await closeProjectManualMeitu(request);
assert.deepEqual(
  calls,
  [
    "open_project_manual_meitu",
    "project_manual_meitu_is_open",
    "save_project_manual_meitu",
    "close_project_manual_meitu",
  ].map((command) => ({ command, args: { request } }))
);
console.log("Manual Project Meitu IPC: exact session/project/photo, no arbitrary source path");
