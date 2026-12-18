import { sendMeituPreviewTouch } from "@shared/lib/tauri";

const MOVE_INTERVAL_MS = 1000 / 60;
type Point = [x: number, y: number];

export function beginMeituTouch(id: string, origin: Point) {
  const send = (action: "down" | "move" | "up" | "cancel", [x, y]: Point) =>
    sendMeituPreviewTouch(id, action, x, y);
  let latest: Point | undefined;
  let timer: number | undefined;
  let sending = true;
  let closed = false;
  let nextMoveAt = 0;
  let inFlight = send("down", origin).then(ready);
  void inFlight.catch(() => {});

  function ready() {
    sending = false;
    scheduleMove();
  }

  function scheduleMove() {
    if (closed || sending || timer !== undefined || !latest) return;
    const wait = nextMoveAt - performance.now();
    if (wait > 0) {
      timer = window.setTimeout(() => {
        timer = undefined;
        scheduleMove();
      }, Math.ceil(wait));
      return;
    }

    const point = latest;
    latest = undefined;
    sending = true;
    inFlight = send("move", point).then(() => {
      nextMoveAt = performance.now() + MOVE_INTERVAL_MS;
      ready();
    });
    void inFlight.catch(() => {});
  }

  async function finish(action: "up" | "cancel", point: Point) {
    closed = true;
    window.clearTimeout(timer);
    const hadPendingMove = latest !== undefined;
    latest = undefined;
    await inFlight;
    // Keep a quick drag's first MOVE if UP arrived while DOWN was in flight.
    // Otherwise the terminal point supersedes any queued coordinates.
    let before: number | null;
    try {
      if (action === "up" && hadPendingMove && nextMoveAt === 0) await send("move", point);
    } finally {
      before = await send(action, point);
    }
    return before;
  }

  return {
    move(x: number, y: number) {
      latest = [x, y];
      scheduleMove();
    },
    end: (x: number, y: number) => finish("up", [x, y]),
    cancel: () => finish("cancel", origin),
  };
}
