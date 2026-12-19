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
    // A monitoring probe may wait briefly for an in-flight conversion; the
    // bound stays well below the consumer's 1 s socket read timeout. On a
    // static screen no frame arrives and the probe answers UNCHANGED.
    private static final long LATEST_FRESH_WAIT_NS = 250_000_000L;

    private static volatile boolean running = true;
    private static volatile String drainError;
    private static byte[] latestFrame;
    // RGBA publishing is demand-driven: frames are acquired and closed
    // continuously, but converted only for the initial frame and while a
    // capture or preview request is armed.
    private static final DemandTracker tracker = new DemandTracker();
    private static volatile long diagnosticRequest;
    private static volatile int diagnosticDisplay;
    private static volatile String diagnosticContext = "";
    private static volatile long publishedAt;
    private static volatile long commandStartedAt;
    private static volatile int payloadTransferred;
    private static volatile int payloadExpected;
    private static final java.util.ArrayDeque<String> diagnosticEvents = new java.util.ArrayDeque<String>();

    private static void diagnostic(String stage, String detail) {
        String event = "[display.diag] " + diagnosticContext + " display_id=" + diagnosticDisplay
                + " request_id=" + diagnosticRequest + " ns=" + System.nanoTime()
                + " stage=" + stage + " " + detail;
        synchronized (diagnosticEvents) {
            if (diagnosticEvents.size() == 128) {
                diagnosticEvents.removeFirst();
            }
            diagnosticEvents.addLast(event);
        }
    }

    private static void dumpDiagnostics() {
        String[] snapshot;
        synchronized (diagnosticEvents) {
            snapshot = diagnosticEvents.toArray(new String[0]);
        }
        for (String event : snapshot) {
            System.err.println(event);
        }
    }

    private static void writePayload(DataOutputStream output, byte[] frame) throws Exception {
        int transferred = 0;
        payloadExpected = frame.length;
        payloadTransferred = 0;
        try {
            while (transferred < frame.length) {
                int count = Math.min(65536, frame.length - transferred);
                output.write(frame, transferred, count);
                transferred += count;
                payloadTransferred = transferred;
            }
            output.flush();
            diagnostic("payload_write_done", "transferred=" + transferred);
        } catch (Exception error) {
            diagnostic("payload_write_failure", "expected=" + frame.length
                    + " transferred_at_least=" + transferred + " error=" + error);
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
        while (running) {
            try {
                Object image = acquire.invoke(reader);
                if (image == null) {
                    Thread.sleep(5);
                    continue;
                }
                long sequence;
                boolean convert;
                boolean pending;
                synchronized (ApricotDisplay.class) {
                    sequence = tracker.onAcquired();
                    convert = tracker.shouldConvert();
                    pending = tracker.isArmed();
                    ApricotDisplay.class.notifyAll();
                }
                if (!convert) {
                    // Close promptly: an unconsumed frame must not hold the
                    // producer's buffers and cause backpressure.
                    image.getClass().getMethod("close").invoke(image);
                    continue;
                }
                long start = System.nanoTime();
                diagnostic("conversion_start", "sequence=" + sequence + " pending=" + pending);
                byte[] rgba;
                try {
                    rgba = toRgba(image);
                } finally {
                    image.getClass().getMethod("close").invoke(image);
                }
                long conversionNanos = System.nanoTime() - start;
                diagnostic("conversion_done", "sequence=" + sequence + " elapsed_ns=" + conversionNanos);
                synchronized (ApricotDisplay.class) {
                    tracker.onPublished(sequence, conversionNanos);
                    latestFrame = rgba;
                    publishedAt = System.nanoTime();
                    ApricotDisplay.class.notifyAll();
                }
            } catch (Exception error) {
                if (running) {
                    diagnostic("drain_failure", "error=" + error);
                    dumpDiagnostics();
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
        diagnostic("channel_start", "socket=" + args[0]);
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

            Thread watchdog = new Thread(new Runnable() {
                public void run() {
                    long reported = 0;
                    while (running) {
                        try {
                            Thread.sleep(500);
                        } catch (InterruptedException error) {
                            return;
                        }
                        long started = commandStartedAt;
                        if (started != 0 && started != reported && System.nanoTime() - started >= 1_000_000_000L) {
                            reported = started;
                            diagnostic("command_stalled", "elapsed_ns=" + (System.nanoTime() - started)
                                    + " payload_expected=" + payloadExpected + " payload_transferred_at_least=" + payloadTransferred);
                            dumpDiagnostics();
                        }
                    }
                }
            }, "apricot-diagnostic-watchdog");
            watchdog.setDaemon(true);
            watchdog.start();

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

            BufferedReader commands = new BufferedReader(new InputStreamReader(input, "UTF-8"));
            String command;
            while ((command = commands.readLine()) != null) {
                diagnosticRequest++;
                payloadExpected = 0;
                payloadTransferred = 0;
                commandStartedAt = System.nanoTime();
                diagnostic("command_received", "command=" + command);
                try {
                    handleCommand(command, output);
                    diagnostic("command_done", "command=" + command);
                } catch (Throwable error) {
                    diagnostic("command_failure", "command=" + command + " error=" + error);
                    dumpDiagnostics();
                    // Report failures on the channel instead of silently
                    // killing the session with no diagnostic on stderr.
                    error.printStackTrace();
                    try {
                        output.writeBytes("ERROR handler: " + error + "\n");
                        output.flush();
                    } catch (Exception ignored) {
                    }
                } finally {
                    commandStartedAt = 0;
                }
            }
        } finally {
            diagnostic("channel_close", "drain_error=" + drainError);
            dumpDiagnostics();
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
                    output.writeBytes("ERROR unsupported command\n");
                    output.flush();
                    return;
                }
                try {
                    lastSequence = Long.parseLong(argument);
                } catch (NumberFormatException error) {
                    output.writeBytes("ERROR invalid latest sequence\n");
                    output.flush();
                    return;
                }
            }
            byte[] frame;
            long sequence;
            synchronized (ApricotDisplay.class) {
                if (drainError != null) {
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
                        ApricotDisplay.class.wait(slice);
                    }
                    if (drainError != null) {
                        output.writeBytes("ERROR ImageReader: " + drainError.replace('\n', ' ') + "\n");
                        output.flush();
                        return;
                    }
                    frame = latestFrame;
                    sequence = tracker.publishedSequence();
                    if (frame == null) {
                        output.writeBytes("EMPTY\n");
                        output.flush();
                        return;
                    }
                    if (sequence <= lastSequence) {
                        tracker.disarm();
                        output.writeBytes("UNCHANGED " + sequence + "\n");
                        output.flush();
                        return;
                    }
                }
            }
            diagnostic("frame_selected", "sequence=" + sequence + " age_ns=" + (System.nanoTime() - publishedAt));
            diagnostic("header_write_start", "expected=" + frame.length);
            output.writeBytes("FRAME " + sequence + " " + WIDTH + " " + HEIGHT + " " + frame.length + "\n");
            diagnostic("header_write_done", "sequence=" + sequence);
            diagnostic("payload_write_start", "expected=" + frame.length);
            writePayload(output, frame);
            return;
        }
        if ("stats".equals(command)) {
            // Aggregated device-side counters, read once after a benchmark
            // run rather than per frame.
            String stats;
            synchronized (ApricotDisplay.class) {
                stats = tracker.stats();
            }
            output.writeBytes(stats + "\n");
            output.flush();
            return;
        }
        if (!"capture".equals(command)) {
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
                ApricotDisplay.class.wait(slice);
            }
            if (drainError != null) {
                output.writeBytes("ERROR ImageReader: " + drainError.replace('\n', ' ') + "\n");
                output.flush();
                return;
            }
            if (latestFrame == null) {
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
        diagnostic("frame_selected", "sequence=" + sequence + " age_ns=" + (System.nanoTime() - publishedAt));
        diagnostic("header_write_start", "expected=" + frame.length);
        output.writeBytes("FRAME " + sequence + " " + WIDTH + " " + HEIGHT + " " + frame.length + "\n");
        diagnostic("header_write_done", "sequence=" + sequence);
        diagnostic("payload_write_start", "expected=" + frame.length);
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

    void arm() {
        armed = true;
    }

    void disarm() {
        armed = false;
    }

    boolean shouldConvert() {
        // The initial frame is always converted so the first consumer sees
        // content immediately; afterwards only armed requests convert.
        return publishedSequence == 0 || armed;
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
