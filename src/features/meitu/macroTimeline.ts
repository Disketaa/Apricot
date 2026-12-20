export type MacroFrameKind = "initial" | "afterAction" | "manual" | "recording";

export interface MacroFrame {
  id: string;
  scenarioId: string;
  actionId?: string;
  kind: MacroFrameKind;
  capturedAt: number;
  timelineMs: number;
  width: number;
  height: number;
  image: Blob;
}

const DATABASE = "apricot-macro-timeline";
const STORE = "frames";
const IMAGES = "images";
const BUDGET = 100 * 1024 * 1024;

const encodeCanvas = (canvas: HTMLCanvasElement) =>
  new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/webp", 0.85));

/** Encode the captured PNG without changing its dimensions. */
export const encodeMacroFrame = async (bytes: Uint8Array<ArrayBuffer>): Promise<Blob> => {
  const png = new Blob([bytes], { type: "image/png" });
  let bitmap: ImageBitmap;
  try {
    bitmap = await createImageBitmap(png);
  } catch {
    return png;
  }
  try {
    const canvas = document.createElement("canvas");
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const context = canvas.getContext("2d");
    if (!context) return png;
    context.drawImage(bitmap, 0, 0);
    const encoded = await encodeCanvas(canvas);
    return encoded?.type === "image/webp" ? encoded : png;
  } catch {
    return png;
  } finally {
    bitmap.close();
  }
};

const openDatabase = (): Promise<IDBDatabase> =>
  new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1);
    request.onupgradeneeded = () => {
      const store = request.result.createObjectStore(STORE, { keyPath: "id" });
      store.createIndex("scenarioId", "scenarioId");
      request.result.createObjectStore(IMAGES);
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });

const requestResult = <T>(request: IDBRequest<T>): Promise<T> =>
  new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });

const transactionDone = (transaction: IDBTransaction): Promise<void> =>
  new Promise((resolve, reject) => {
    transaction.oncomplete = () => resolve();
    transaction.onerror = () => reject(transaction.error);
    transaction.onabort = () => reject(transaction.error ?? new Error("Транзакция отменена"));
  });

export type MacroFrameMetadata = Omit<MacroFrame, "image"> & { imageSize: number };

let pendingSaves = 0;
let storageQueue: Promise<void> = Promise.resolve();
export const waitForMacroFrameQueue = (): Promise<void> => storageQueue;
const MAX_PENDING_SAVES = 4;

const enqueueStorageOperation = <T>(operation: () => Promise<T>): Promise<T> => {
  const result = storageQueue.then(operation);
  storageQueue = result.then(
    () => undefined,
    () => undefined
  );
  return result;
};

export const queueMacroFrame = (
  metadata: Omit<MacroFrame, "image">,
  source: Uint8Array<ArrayBuffer> | HTMLCanvasElement
): Promise<void> => {
  if (pendingSaves >= MAX_PENDING_SAVES) {
    return Promise.reject(new Error("Очередь сохранения снимков заполнена. Попробуйте ещё раз."));
  }
  // Snapshot the live canvas now, before another frame can be painted.
  const captured = source instanceof Uint8Array ? null : encodeCanvas(source);
  pendingSaves += 1;
  return enqueueStorageOperation(async () => {
    const image = source instanceof Uint8Array ? await encodeMacroFrame(source) : await captured;
    if (!image) throw new Error("Не удалось сохранить кадр записи.");
    await saveMacroFrame({ ...metadata, image });
  }).finally(() => {
    pendingSaves -= 1;
  });
};

export const queueDeleteMacroFrames = (scenarioId: string, actionId?: string): Promise<void> =>
  enqueueStorageOperation(() => deleteMacroFrames(scenarioId, actionId));

/** Store metadata and its image atomically, enforcing a shared storage budget. */
export const saveMacroFrame = async (frame: MacroFrame): Promise<void> => {
  const db = await openDatabase();
  try {
    const tx = db.transaction([STORE, IMAGES], "readwrite");
    const done = transactionDone(tx);
    const store = tx.objectStore(STORE);
    const frames = await requestResult<MacroFrameMetadata[]>(store.getAll());
    const used = frames.reduce((sum, item) => sum + (item.id === frame.id ? 0 : item.imageSize), 0);
    if (used + frame.image.size > BUDGET) {
      tx.abort();
      await done.catch(() => undefined);
      throw new Error("Место для истории снимков закончилось: лимит 100 МиБ.");
    }
    const { image, ...metadata } = frame;
    store.put({ ...metadata, imageSize: image.size });
    tx.objectStore(IMAGES).put(image, frame.id);
    await done;
  } finally {
    db.close();
  }
};

export const listMacroFrames = async (scenarioId: string): Promise<MacroFrameMetadata[]> => {
  const db = await openDatabase();
  try {
    const tx = db.transaction(STORE, "readonly");
    const frames = await requestResult<MacroFrameMetadata[]>(
      tx.objectStore(STORE).index("scenarioId").getAll(scenarioId)
    );
    return frames.sort((a, b) => a.timelineMs - b.timelineMs);
  } finally {
    db.close();
  }
};

export const getMacroFrame = async (id: string): Promise<MacroFrame | undefined> => {
  const db = await openDatabase();
  try {
    const tx = db.transaction([STORE, IMAGES], "readonly");
    const metadataRequest = tx.objectStore(STORE).get(id);
    const imageRequest = tx.objectStore(IMAGES).get(id);
    const [metadata, image] = await Promise.all([
      requestResult<MacroFrameMetadata | undefined>(metadataRequest),
      requestResult<Blob | undefined>(imageRequest),
    ]);
    return metadata && image ? { ...metadata, image } : undefined;
  } finally {
    db.close();
  }
};

export const moveManualMacroFrame = async (
  scenarioId: string,
  id: string,
  timelineMs: number
): Promise<void> => {
  if (!Number.isFinite(timelineMs) || timelineMs < 0) throw new Error("Invalid timeline position");
  const db = await openDatabase();
  try {
    const tx = db.transaction(STORE, "readwrite");
    const done = transactionDone(tx);
    const store = tx.objectStore(STORE);
    const frame = await requestResult<MacroFrameMetadata | undefined>(store.get(id));
    if (frame?.scenarioId === scenarioId && frame.kind === "manual") {
      store.put({ ...frame, timelineMs });
    }
    await done;
  } finally {
    db.close();
  }
};

export const deleteMacroFrames = async (scenarioId: string, actionId?: string): Promise<void> => {
  const db = await openDatabase();
  try {
    const tx = db.transaction([STORE, IMAGES], "readwrite");
    const done = transactionDone(tx);
    const store = tx.objectStore(STORE);
    const frames = await requestResult<MacroFrameMetadata[]>(
      store.index("scenarioId").getAll(scenarioId)
    );
    for (const frame of frames) {
      if (!actionId || frame.actionId === actionId) {
        store.delete(frame.id);
        tx.objectStore(IMAGES).delete(frame.id);
      }
    }
    await done;
  } finally {
    db.close();
  }
};

export const frameAtTime = (
  frames: MacroFrameMetadata[],
  time: number
): MacroFrameMetadata | undefined => {
  let left = 0;
  let right = frames.length;
  while (left < right) {
    const middle = Math.floor((left + right) / 2);
    if (frames[middle].timelineMs <= time) left = middle + 1;
    else right = middle;
  }
  return frames[left - 1];
};
