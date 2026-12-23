interface ImageEntry {
  image: HTMLImageElement;
  decoded: boolean;
  cancel: () => void;
  done: Promise<HTMLImageElement>;
}

// Keep only the active sources and the two immediate neighbours. The displayed
// frame may briefly own an evicted image until the next complete frame is ready.
export class ViewportImageCache {
  private entries = new Map<string, ImageEntry>();

  private warmQueue: string[] = [];
  private warming = false;

  warm(urls: readonly string[]) {
    this.warmQueue = [...new Set(urls)];
    if (!this.warming) void this.drain();
  }

  private async drain() {
    this.warming = true;
    try {
      while (this.warmQueue.length) {
        const url = this.warmQueue.shift()!;
        if (!this.ready(url)) await this.load(url, "low").catch(() => undefined);
      }
    } finally {
      this.warming = false;
    }
  }

  keep(urls: readonly string[]) {
    this.warmQueue = this.warmQueue.filter((url) => urls.includes(url));
    for (const [url, entry] of this.entries) {
      if (urls.includes(url)) continue;
      this.entries.delete(url);
      if (!entry.decoded) {
        entry.cancel();
        entry.image.removeAttribute("src");
      }
    }
  }

  ready(url: string) {
    const entry = this.entries.get(url);
    return entry?.decoded ? entry.image : undefined;
  }

  load(url: string, priority: "low" | "high") {
    const existing = this.entries.get(url);
    if (existing) {
      if (priority === "high") existing.image.fetchPriority = "high";
      return existing.done;
    }
    const image = new Image();
    image.decoding = "async";
    image.draggable = false;
    image.fetchPriority = priority;
    image.src = url;
    // The browser may suspend decode while a window is occluded. Eviction must
    // release the preload slot even if that old native promise has not settled.
    let cancel!: () => void;
    const canceled = new Promise<never>((_, reject) => {
      cancel = () => reject(new DOMException("Image no longer needed", "AbortError"));
    });
    const entry: ImageEntry = {
      cancel,
      image,
      decoded: false,
      done: Promise.race([image.decode(), canceled])
        .then(() => {
          entry.decoded = true;
          return image;
        })
        .catch((error: unknown) => {
          if (this.entries.get(url) === entry) this.entries.delete(url);
          throw error;
        }),
    };
    this.entries.set(url, entry);
    return entry.done;
  }
}
