interface ThumbnailEntry {
  load: () => Promise<ArrayBuffer>;
  priority: () => number;
  subscribers: Set<(url: string | null) => void>;
  started: boolean;
  url?: string;
  bytes: number;
}

export function createThumbnailQueue({
  concurrency,
  entryLimit,
  byteLimit,
  createUrl,
  revokeUrl,
}: {
  concurrency: number;
  entryLimit: number;
  byteLimit: number;
  createUrl: (bytes: ArrayBuffer) => string;
  revokeUrl: (url: string) => void;
}) {
  const entries = new Map<string, ThumbnailEntry>();
  const pending = new Map<string, ThumbnailEntry>();
  const idle = new Map<string, { url: string; bytes: number }>();
  let idleBytes = 0;
  let active = 0;
  let scheduled = false;

  function takeIdle(key: string) {
    const cached = idle.get(key);
    if (cached) {
      idle.delete(key);
      idleBytes -= cached.bytes;
    }
    return cached;
  }

  function retire(key: string, entry: ThumbnailEntry) {
    entries.delete(key);
    pending.delete(key);
    if (!entry.url) return;
    idle.set(key, { url: entry.url, bytes: entry.bytes });
    idleBytes += entry.bytes;
    while (idle.size > entryLimit || idleBytes > byteLimit) {
      const oldest = idle.keys().next().value;
      if (oldest === undefined) break;
      const evicted = takeIdle(oldest);
      if (evicted) revokeUrl(evicted.url);
    }
  }

  function schedule() {
    if (scheduled || active >= concurrency || !pending.size) return;
    scheduled = true;
    queueMicrotask(() => {
      scheduled = false;
      while (active < concurrency && pending.size) {
        let next: [string, ThumbnailEntry] | undefined;
        for (const candidate of pending) {
          if (!next || candidate[1].priority() > next[1].priority()) next = candidate;
        }
        if (!next) break;
        const [key, entry] = next;
        pending.delete(key);
        entry.started = true;
        active++;
        void Promise.resolve()
          .then(entry.load)
          .then((bytes) => {
            entry.url = createUrl(bytes);
            entry.bytes = bytes.byteLength;
          })
          .catch(() => undefined)
          .finally(() => {
            active--;
            if (!entry.subscribers.size || !entry.url) retire(key, entry);
            for (const subscriber of entry.subscribers) subscriber(entry.url ?? null);
            schedule();
          });
      }
    });
  }

  return function subscribe(
    key: string,
    load: () => Promise<ArrayBuffer>,
    subscriber: (url: string | null) => void,
    priority: () => number = () => 0
  ) {
    let entry = entries.get(key);
    if (!entry) {
      const cached = takeIdle(key);
      entry = {
        load,
        priority,
        subscribers: new Set(),
        started: !!cached,
        url: cached?.url,
        bytes: cached?.bytes ?? 0,
      };
      entries.set(key, entry);
      if (!cached) pending.set(key, entry);
    }
    const current = entry;
    current.subscribers.add(subscriber);
    if (current.url) subscriber(current.url);
    schedule();
    return () => {
      current.subscribers.delete(subscriber);
      if (
        entries.get(key) === current &&
        !current.subscribers.size &&
        (!current.started || current.url)
      ) {
        retire(key, current);
      }
    };
  };
}
