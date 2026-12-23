import java.io.BufferedReader;
import java.io.DataOutputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.lang.reflect.Array;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.nio.ByteBuffer;

public final class ApricotDisplay {
    private static final int WIDTH = 374;
    private static final int HEIGHT = 806;
    private static final long CAPTURE_TIMEOUT_NS = 2_000_000_000L;
    private static final long OBSERVATION_NS = 45_000_000_000L;
    // A monitoring probe may wait briefly for an in-flight conversion; the
    // bound stays well below the consumer's 1 s socket read timeout. On a
    // static screen no frame arrives and the probe answers UNCHANGED.
    private static final long LATEST_FRESH_WAIT_NS = 250_000_000L;

    private static volatile boolean running = true;
    private static volatile String drainError;
    private static byte[] latestFrame;
    // RGBA publishing is demand-driven: frames are acquired and closed
    // continuously, but converted only for the initial frame and while a
    // capture or preview request is armed. Templates can open a bounded
    // observation window so the final acquired image is never skipped.
    private static final DemandTracker tracker = new DemandTracker();
    private static volatile String diagnosticContext = "";
    private static volatile int diagnosticDisplay;

    // One in-memory command; slow-command evidence goes to the existing stderr only.
    private static volatile long traceActive;
    private static volatile long traceStartedNs;
    private static volatile long traceReceiveMs;
    private static volatile long traceHeaderNs;
    private static volatile String tracePhase;
    private static volatile String traceKind;
    private static final long TRACE_SLOW_NS = 750_000_000L;

    private static String traceKind(String command) {
        if (command.startsWith("observe snapshot ")) return "observe-snapshot";
        if ("observe start".equals(command)) return "observe-start";
        if ("observe stop".equals(command)) return "observe-stop";
        if (command.startsWith("latest")) return "latest";
        if ("capture".equals(command)) return "capture";
        if ("stats".equals(command)) return "stats";
        return "unknown";
    }

    private static void traceHeader() {
        if (traceActive != 0 && traceHeaderNs == 0) {
            traceHeaderNs = System.nanoTime();
            tracePhase = "header_write";
        }
    }

    private static void traceSlowCommands(String session, int helperPid) {
        long reported = 0;
        int remaining = 4;
        while (running && remaining > 0) {
            try {
                Thread.sleep(100);
            } catch (InterruptedException stopped) {
                return;
            }
            long id = traceActive;
            long started = traceStartedNs;
            long received = traceReceiveMs;
            long header = traceHeaderNs;
            String phase = tracePhase;
            String kind = traceKind;
            long elapsed = System.nanoTime() - started;
            if (id == 0 || id == reported || elapsed < TRACE_SLOW_NS || traceActive != id) continue;
            remaining--;
            reported = id;
            System.err.println("[display.capture-trace] session=" + session
                    + " helper_pid=" + helperPid + " display_id=" + diagnosticDisplay
                    + " seq=" + id + " command=" + kind + " phase=" + phase
                    + " android_receive_unix_ms=" + received + " elapsed_ms=" + elapsed / 1_000_000
                    + " header_after_receive_ms=" + (header == 0 ? -1 : (header - started) / 1_000_000));
        }
    }

    private static void writePayload(DataOutputStream output, byte[] frame) throws Exception {
        tracePhase = "payload_write";
        int transferred = 0;
        try {
            while (transferred < frame.length) {
                int count = Math.min(65536, frame.length - transferred);
                output.write(frame, transferred, count);
                transferred += count;
            }
            output.flush();
        } catch (Exception error) {
            System.err.println("[display.error] " + diagnosticContext + " display_id=" + diagnosticDisplay + " stage=payload_write expected=" + frame.length + " transferred=" + transferred + " error=" + error);
            throw error;
        }
    }

    private static int flag(Class<?> type, String name) throws Exception {
        try {
            return type.getField(name).getInt(null);
        } catch (NoSuchFieldException ignored) {
            return 0;
        }
    }

    private static final java.util.HashMap<String, Method> METHODS = new java.util.HashMap<>();

    // toRgba runs once per acquired frame; caching the reflection lookups keeps
    // the conversion path free of repeated getMethod() scans.
    private static Method method(Class<?> type, String name, Class<?>... parameters)
            throws Exception {
        String key = type.getName() + "#" + name;
        Method cached;
        synchronized (METHODS) {
            cached = METHODS.get(key);
        }
        if (cached != null) {
            return cached;
        }
        Method found = type.getMethod(name, parameters);
        synchronized (METHODS) {
            METHODS.put(key, found);
        }
        return found;
    }

    static byte[] toRgba(Object image) throws Exception {
        int width = ((Integer) method(image.getClass(), "getWidth").invoke(image)).intValue();
        int height = ((Integer) method(image.getClass(), "getHeight").invoke(image)).intValue();
        Object planes = method(image.getClass(), "getPlanes").invoke(image);
        Object plane = Array.get(planes, 0);
        ByteBuffer buffer = (ByteBuffer) method(plane.getClass(), "getBuffer").invoke(plane);
        int pixelStride = ((Integer) method(plane.getClass(), "getPixelStride").invoke(plane))
                .intValue();
        int rowStride = ((Integer) method(plane.getClass(), "getRowStride").invoke(plane))
                .intValue();
        if (pixelStride < 4) {
            throw new IllegalStateException("Unexpected ImageReader pixel stride: " + pixelStride);
        }
        byte[] rgba = new byte[width * height * 4];
        int rowBytes = width * 4;
        int start = buffer.position();
        if (pixelStride == 4) {
            if (rowStride == rowBytes && buffer.limit() - start >= rgba.length) {
                // Tightly packed plane: one bulk copy for the whole frame.
                buffer.position(start);
                buffer.get(rgba, 0, rgba.length);
                return rgba;
            }
            if (rowStride >= rowBytes) {
                // Padded rows: bulk copy each row, skipping row padding. The
                // final row needs no trailing padding beyond its own pixels.
                for (int y = 0; y < height; y++) {
                    buffer.position(start + y * rowStride);
                    buffer.get(rgba, y * rowBytes, rowBytes);
                }
                return rgba;
            }
        }
        // Non-standard pixel stride: copy channel by channel per pixel.
        for (int y = 0; y < height; y++) {
            int source = start + y * rowStride;
            int destination = y * rowBytes;
            for (int x = 0; x < width; x++) {
                int input = source + x * pixelStride;
                int output = destination + x * 4;
                rgba[output] = buffer.get(input);
                rgba[output + 1] = buffer.get(input + 1);
                rgba[output + 2] = buffer.get(input + 2);
                rgba[output + 3] = buffer.get(input + 3);
            }
        }
        return rgba;
    }

    private static void drainImages(Object reader, Method acquire) {
        int consecutiveFailures = 0;
        // Bounded recovery: after this many consecutive per-frame conversion
        // failures, the ImageReader is treated as terminally unhealthy and the
        // drain thread stops so consumers can recreate the display.
        final int MAX_CONSECUTIVE_FAILURES = 10;
        while (running) {
            try {
                Object image = acquire.invoke(reader);
                if (image == null) {
                    Thread.sleep(5);
                    continue;
                }
                long sequence;
                boolean convert;
                synchronized (ApricotDisplay.class) {
                    sequence = tracker.onAcquired();
                    convert = tracker.shouldConvert();
                    ApricotDisplay.class.notifyAll();
                }
                if (!convert) {
                    // Close promptly: an unconsumed frame must not hold the
                    // producer's buffers and cause backpressure.
                    image.getClass().getMethod("close").invoke(image);
                    continue;
                }
                long start = System.nanoTime();
                byte[] rgba = null;
                boolean conversionOk;
                try {
                    rgba = toRgba(image);
                    conversionOk = true;
                    consecutiveFailures = 0;
                } catch (Exception conversionError) {
                    conversionOk = false;
                    // Recoverable per-frame conversion failure (bad stride,
                    // truncated buffer, unexpected geometry): log, close the
                    // image, and continue. Never serve a stale frame as fresh:
                    // latestFrame and publishedSequence are not updated on
                    // failure, so consumers keep seeing the last good frame
                    // with its old sequence.
                    System.err.println("[display.error] " + diagnosticContext
                            + " display_id=" + diagnosticDisplay + " stage=conversion sequence=" + sequence
                            + " error=" + conversionError);
                    consecutiveFailures++;
                    if (consecutiveFailures >= MAX_CONSECUTIVE_FAILURES) {
                        synchronized (ApricotDisplay.class) {
                            drainError = "ImageReader conversion failed " + consecutiveFailures
                                    + " times consecutively: " + conversionError;
                            ApricotDisplay.class.notifyAll();
                        }
                    }
                } finally {
                    // Always release the image: a close failure means image
                    // ownership cannot be safely relinquished, which is
                    // terminal. Propagate to the outer handler so consumers
                    // see the error and recreate the display.
                    image.getClass().getMethod("close").invoke(image);
                }
                if (!conversionOk) {
                    if (consecutiveFailures >= MAX_CONSECUTIVE_FAILURES) {
                        return;
                    }
                    continue;
                }
                long conversionNanos = System.nanoTime() - start;
                synchronized (ApricotDisplay.class) {
                    tracker.onPublished(sequence, conversionNanos);
                    latestFrame = rgba;
                    ApricotDisplay.class.notifyAll();
                }
            } catch (Exception error) {
                // Terminal failure: acquireLatestImage or the ImageReader
                // itself is dead. Do not recover: consumers must see the
                // error and recreate the display.
                if (running) {
                    drainError = error.toString();
                    synchronized (ApricotDisplay.class) {
                        ApricotDisplay.class.notifyAll();
                    }
                }
                return;
            }
        }
    }

    private static int flagValue(Class<?> type, String name) {
        try {
            return flag(type, name);
        } catch (Exception error) {
            throw new IllegalStateException(error);
        }
    }

    public static void main(String[] args) throws Exception {
        if (args.length < 1) {
            throw new IllegalArgumentException("Expected one local socket name");
        }
        diagnosticContext = "worker_id=" + (args.length > 1 ? args[1] : "?")
                + " user_id=" + (args.length > 2 ? args[2] : "?");

        Class.forName("android.os.Looper").getMethod("prepare").invoke(null);
        Class<?> readerClass = Class.forName("android.media.ImageReader");
        Object reader = readerClass.getMethod("newInstance", int.class, int.class, int.class, int.class)
                .invoke(null, WIDTH, HEIGHT, 1, 2);
        Object virtualDisplay = null;
        Object client = null;
        try {
            Class<?> surfaceClass = Class.forName("android.view.Surface");
            Object surface = readerClass.getMethod("getSurface").invoke(reader);
            Class<?> fakeContextClass = Class.forName("com.genymobile.scrcpy.FakeContext");
            Object context = fakeContextClass.getMethod("get").invoke(null);
            Class<?> contextClass = Class.forName("android.content.Context");
            Class<?> displayManagerClass = Class.forName("android.hardware.display.DisplayManager");
            Constructor<?> constructor = displayManagerClass.getDeclaredConstructor(contextClass);
            constructor.setAccessible(true);
            Object manager = constructor.newInstance(context);

            int flags = flagValue(displayManagerClass, "VIRTUAL_DISPLAY_FLAG_PUBLIC")
                    | flagValue(displayManagerClass, "VIRTUAL_DISPLAY_FLAG_PRESENTATION")
                    | flagValue(displayManagerClass, "VIRTUAL_DISPLAY_FLAG_SUPPORTS_TOUCH")
                    | flagValue(displayManagerClass, "VIRTUAL_DISPLAY_FLAG_ROTATES_WITH_CONTENT")
                    | flagValue(displayManagerClass, "VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY")
                    | flagValue(displayManagerClass, "VIRTUAL_DISPLAY_FLAG_TRUSTED")
                    | flagValue(displayManagerClass, "VIRTUAL_DISPLAY_FLAG_OWN_DISPLAY_GROUP")
                    | flagValue(displayManagerClass, "VIRTUAL_DISPLAY_FLAG_ALWAYS_UNLOCKED")
                    | flagValue(displayManagerClass, "VIRTUAL_DISPLAY_FLAG_TOUCH_FEEDBACK_DISABLED");
            Method create = displayManagerClass.getMethod(
                    "createVirtualDisplay", String.class, int.class, int.class, int.class,
                    surfaceClass, int.class);
            virtualDisplay = create.invoke(manager, "ApricotProject", WIDTH, HEIGHT, 160, surface, flags);
            Object display = virtualDisplay.getClass().getMethod("getDisplay").invoke(virtualDisplay);
            int id = ((Integer) display.getClass().getMethod("getDisplayId").invoke(display)).intValue();
            diagnosticDisplay = id;


            Method acquire = readerClass.getMethod("acquireLatestImage");
            Thread drain = new Thread(new Runnable() {
                public void run() {
                    drainImages(reader, acquire);
                }
            }, "apricot-image-reader");
            drain.setDaemon(true);
            drain.start();

            Class<?> serverSocketClass = Class.forName("android.net.LocalServerSocket");
            Object serverSocket = serverSocketClass.getConstructor(String.class).newInstance(args[0]);
            try {
                client = serverSocketClass.getMethod("accept").invoke(serverSocket);
            } finally {
                serverSocketClass.getMethod("close").invoke(serverSocket);
            }
            Class<?> localSocketClass = Class.forName("android.net.LocalSocket");
            InputStream input = (InputStream) localSocketClass.getMethod("getInputStream").invoke(client);
            OutputStream outputStream = (OutputStream) localSocketClass.getMethod("getOutputStream").invoke(client);
            DataOutputStream output = new DataOutputStream(outputStream);
            output.writeBytes("APRICOT_DISPLAY " + id + "\n");
            output.flush();

            int pid = 0;
            try {
                pid = (Integer) Class.forName("android.os.Process").getMethod("myPid").invoke(null);
            } catch (Exception ignored) {
                // Capture must not depend on diagnostic identity.
            }
            final int helperPid = pid;
            final String traceSession = args[0].matches("apricot_display_[0-9a-f]{8}") ? args[0] : "unknown";
            System.err.println("[display.capture-trace] helper_pid=" + helperPid
                    + " session=" + traceSession + " display_id=" + diagnosticDisplay);
            try {
                Thread trace = new Thread(() -> traceSlowCommands(traceSession, helperPid), "apricot-capture-trace");
                trace.setDaemon(true);
                trace.start();
            } catch (RuntimeException ignored) {
                // Optional evidence only.
            }
            BufferedReader commands = new BufferedReader(new InputStreamReader(input, "UTF-8"));
            String command;
            long traceSequence = 0;
            while ((command = commands.readLine()) != null) {
                long commandStartedAt = System.nanoTime();
                traceStartedNs = commandStartedAt;
                traceReceiveMs = System.currentTimeMillis();
                traceHeaderNs = 0;
                tracePhase = "handler";
                traceKind = traceKind(command);
                traceActive = ++traceSequence;

                try {
                    handleCommand(command, output);

                } catch (Throwable error) {
                    System.err.println("[display.error] " + diagnosticContext + " display_id=" + diagnosticDisplay + " stage=" + command + " elapsed_ms=" + (System.nanoTime() - commandStartedAt) / 1_000_000 + " error=" + error);

                    // Report failures on the channel instead of silently
                    // killing the session with no diagnostic on stderr.
                    error.printStackTrace();
                    try {
                        traceHeader();
                        output.writeBytes("ERROR handler: " + error + "\n");
                        output.flush();
                    } catch (Exception ignored) {
                    }
                } finally {
                    traceActive = 0;
                }
            }
        } finally {

            running = false;
            if (client != null) {
                try {
                    Class.forName("android.net.LocalSocket").getMethod("close").invoke(client);
                } catch (Exception ignored) {
                }
            }
            if (virtualDisplay != null) {
                virtualDisplay.getClass().getMethod("release").invoke(virtualDisplay);
            }
            readerClass.getMethod("close").invoke(reader);
            synchronized (ApricotDisplay.class) {
                ApricotDisplay.class.notifyAll();
            }
        }
    }

    private static void handleCommand(String command, DataOutputStream output) throws Exception {
        if (command.startsWith("latest")) {
            // Non-blocking monitoring snapshot: report whatever frame is
            // cached right now without waiting for fresh content. The
            // consumer passes its last seen sequence; an older or equal
            // cached frame answers with a lightweight UNCHANGED header
            // instead of transferring the full RGBA payload again.
            long lastSequence = 0;
            if (!"latest".equals(command)) {
                String argument = command.substring("latest".length()).trim();
                if (argument.isEmpty()) {
                    traceHeader();
                    output.writeBytes("ERROR unsupported command\n");
                    output.flush();
                    return;
                }
                try {
                    lastSequence = Long.parseLong(argument);
                } catch (NumberFormatException error) {
                    traceHeader();
                    output.writeBytes("ERROR invalid latest sequence\n");
                    output.flush();
                    return;
                }
            }
            byte[] frame;
            long sequence;
            synchronized (ApricotDisplay.class) {
                if (drainError != null) {
                    traceHeader();
                    output.writeBytes("ERROR ImageReader: " + drainError.replace('\n', ' ') + "\n");
                    output.flush();
                    return;
                }
                if (latestFrame != null && tracker.publishedSequence() > lastSequence) {
                    // Cached frame is already newer than what the
                    // consumer saw: answer from the immutable cache
                    // without any conversion.
                    frame = latestFrame;
                    sequence = tracker.publishedSequence();
                } else {
                    // Stale or missing cache: arm the drain so the
                    // next acquired frame is converted, and wait
                    // briefly for it (static screens answer UNCHANGED).
                    tracker.arm();
                    long deadline = System.nanoTime() + LATEST_FRESH_WAIT_NS;
                    while ((latestFrame == null
                            || tracker.publishedSequence() <= lastSequence)
                            && drainError == null && running) {
                        long remaining = deadline - System.nanoTime();
                        // wait(0) means "wait forever" in Java: never pass a
                        // sub-millisecond remainder as zero.
                        long slice = Math.min(remaining, 50_000_000L) / 1_000_000L;
                        if (slice <= 0) {
                            break;
                        }
                        tracePhase = "waiting_for_frame";
                        ApricotDisplay.class.wait(slice);
                    }
                    if (drainError != null) {
                        traceHeader();
                        output.writeBytes("ERROR ImageReader: " + drainError.replace('\n', ' ') + "\n");
                        output.flush();
                        return;
                    }
                    frame = latestFrame;
                    sequence = tracker.publishedSequence();
                    if (frame == null) {
                        traceHeader();
                        output.writeBytes("EMPTY\n");
                        output.flush();
                        return;
                    }
                    if (sequence <= lastSequence) {
                        tracker.disarm();
                        traceHeader();
                        output.writeBytes("UNCHANGED " + sequence + "\n");
                        output.flush();
                        return;
                    }
                }
            }


            traceHeader();
            output.writeBytes("FRAME " + sequence + " " + WIDTH + " " + HEIGHT + " " + frame.length + "\n");


            writePayload(output, frame);
            return;
        }
        if ("observe start".equals(command) || "observe stop".equals(command)) {
            synchronized (ApricotDisplay.class) {
                if ("observe start".equals(command) && drainError != null) {
                    traceHeader();
                    output.writeBytes("ERROR ImageReader: " + drainError.replace('\n', ' ') + "\n");
                    output.flush();
                    return;
                }
                if ("observe start".equals(command)) {
                    tracker.startObservation(System.nanoTime(), OBSERVATION_NS);
                    traceHeader();
                    output.writeBytes("OBSERVING " + tracker.acquiredSequence() + "\n");
                } else {
                    tracker.stopObservation();
                    traceHeader();
                    output.writeBytes("OBSERVATION_STOPPED\n");
                }
            }
            output.flush();
            return;
        }
        if (command.startsWith("observe snapshot ")) {
            long cursor;
            try {
                cursor = Long.parseLong(command.substring("observe snapshot ".length()));
            } catch (NumberFormatException ignored) {
                traceHeader();
                output.writeBytes("ERROR invalid observation cursor\n");
                output.flush();
                return;
            }
            long acquired;
            long published;
            byte[] payload;
            synchronized (ApricotDisplay.class) {
                if (!tracker.observationActive(System.nanoTime()) || drainError != null) {
                    String detail = drainError == null ? "observation expired or stopped" : drainError;
                    traceHeader();
                    output.writeBytes("ERROR ImageReader: " + detail.replace('\n', ' ') + "\n");
                    output.flush();
                    return;
                }
                acquired = tracker.acquiredSequence();
                published = tracker.publishedSequence();
                payload = latestFrame != null && published > cursor ? latestFrame : null;
            }
            traceHeader();
            output.writeBytes("FRAME " + published + " " + WIDTH + " " + HEIGHT + " "
                    + (payload == null ? 0 : payload.length) + " " + acquired + "\n");
            if (payload == null) {
                output.flush();
            } else {
                writePayload(output, payload);
            }
            return;
        }
        if ("stats".equals(command)) {
            // Aggregated device-side counters, read once after a benchmark
            // run rather than per frame.
            String stats;
            synchronized (ApricotDisplay.class) {
                stats = tracker.stats();
            }
            traceHeader();
            output.writeBytes(stats + "\n");
            output.flush();
            return;
        }
        if (!"capture".equals(command)) {
            traceHeader();
            output.writeBytes("ERROR unsupported command\n");
            output.flush();
            return;
        }
        long requestedAfter;
        synchronized (ApricotDisplay.class) {
            requestedAfter = tracker.publishedSequence();
            tracker.arm();
        }
        byte[] frame;
        long sequence;
        synchronized (ApricotDisplay.class) {
            long deadline = System.nanoTime() + CAPTURE_TIMEOUT_NS;
            while (tracker.publishedSequence() <= requestedAfter && drainError == null && running) {
                long remaining = deadline - System.nanoTime();
                // wait(0) means "wait forever" in Java: never pass a
                // sub-millisecond remainder as zero.
                long slice = Math.min(remaining, 50_000_000L) / 1_000_000L;
                if (slice <= 0) {
                    break;
                }
                tracePhase = "waiting_for_frame";
                ApricotDisplay.class.wait(slice);
            }
            if (drainError != null) {
                traceHeader();
                output.writeBytes("ERROR ImageReader: " + drainError.replace('\n', ' ') + "\n");
                output.flush();
                return;
            }
            if (latestFrame == null) {
                traceHeader();
                output.writeBytes("ERROR timed out waiting for an ImageReader frame\n");
                output.flush();
                return;
            }
            sequence = tracker.publishedSequence();
            if (sequence <= requestedAfter) {
                // Static screen fallback: no fresh frame arrived, keep
                // the cached one and stop the armed conversion.
                tracker.disarm();
            }
            frame = latestFrame;
        }


        traceHeader();
        output.writeBytes("FRAME " + sequence + " " + WIDTH + " " + HEIGHT + " " + frame.length + "\n");


        writePayload(output, frame);
    }
}

// Guards are held by callers (ApricotDisplay.class monitor), so this class is
// deliberately unsynchronized. Distinguish two sequences: acquired frames are
// counted for every drained image, while only converted frames advance the
// published RGBA sequence seen by consumers.
final class DemandTracker {
    private boolean armed;
    private long acquiredSequence;
    private long publishedSequence;
    private long convertedFrames;
    private long conversionNanos;
    private long observationDeadline;

    void arm() {
        armed = true;
    }

    void disarm() {
        armed = false;
    }

    boolean shouldConvert() {
        return publishedSequence == 0 || armed
                || (observationDeadline != 0 && observationActive(System.nanoTime()));
    }

    void startObservation(long now, long duration) {
        observationDeadline = now + duration;
    }

    boolean observationActive(long now) {
        return observationDeadline != 0 && observationDeadline - now > 0;
    }

    void stopObservation() {
        observationDeadline = 0;
    }

    long acquiredSequence() {
        return acquiredSequence;
    }

    boolean isArmed() {
        return armed;
    }

    long onAcquired() {
        return ++acquiredSequence;
    }

    // Publishing is one-shot: the arm is consumed by the frame it produced.
    void onPublished(long sequence, long nanos) {
        publishedSequence = sequence;
        convertedFrames++;
        conversionNanos += nanos;
        armed = false;
    }

    long publishedSequence() {
        return publishedSequence;
    }

    String stats() {
        return "STATS " + acquiredSequence + " " + convertedFrames + " " + conversionNanos;
    }
}
