import { getMeituPreview } from "@shared/lib/tauri";

let pending: Promise<void> = Promise.resolve();
export const waitForMeituPreview = (): Promise<void> => pending;

/** Serialize captures without reusing an earlier result. */
export const captureMeituPreview = (afterAction = false): ReturnType<typeof getMeituPreview> => {
  const result = pending.then(() => getMeituPreview(afterAction));
  pending = result.then(
    () => undefined,
    () => undefined
  );
  return result;
};
