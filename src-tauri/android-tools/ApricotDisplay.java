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

    private static volatile boolean running = true;
    private static volatile String drainError;
    private static byte[] latestFrame;
    private static long frameSequence;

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
                try {
                    byte[] rgba = toRgba(image);
                    synchronized (ApricotDisplay.class) {
                        latestFrame = rgba;
                        frameSequence++;
                        ApricotDisplay.class.notifyAll();
                    }
                } finally {
                    image.getClass().getMethod("close").invoke(image);
                }
            } catch (Exception error) {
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
        if (args.length != 1) {
            throw new IllegalArgumentException("Expected one local socket name");
        }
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
                            continue;
                        }
                        try {
                            lastSequence = Long.parseLong(argument);
                        } catch (NumberFormatException error) {
                            output.writeBytes("ERROR invalid latest sequence\n");
                            output.flush();
                            continue;
                        }
                    }
                    byte[] frame;
                    long sequence;
                    synchronized (ApricotDisplay.class) {
                        if (drainError != null) {
                            output.writeBytes("ERROR ImageReader: " + drainError.replace('\n', ' ') + "\n");
                            output.flush();
                            continue;
                        }
                        frame = latestFrame;
                        sequence = frameSequence;
                    }
                    if (frame == null) {
                        output.writeBytes("EMPTY\n");
                        output.flush();
                        continue;
                    }
                    if (sequence <= lastSequence) {
                        output.writeBytes("UNCHANGED " + sequence + "\n");
                        output.flush();
                        continue;
                    }
                    output.writeBytes("FRAME " + sequence + " " + WIDTH + " " + HEIGHT + " " + frame.length + "\n");
                    output.write(frame);
                    output.flush();
                    continue;
                }
                if (!"capture".equals(command)) {
                    output.writeBytes("ERROR unsupported command\n");
                    output.flush();
                    continue;
                }
                long requestedAfter;
                synchronized (ApricotDisplay.class) {
                    requestedAfter = frameSequence;
                }
                byte[] frame;
                long sequence;
                synchronized (ApricotDisplay.class) {
                    long deadline = System.nanoTime() + CAPTURE_TIMEOUT_NS;
                    while (frameSequence <= requestedAfter && drainError == null && running) {
                        long remaining = deadline - System.nanoTime();
                        if (remaining <= 0) {
                            break;
                        }
                        ApricotDisplay.class.wait(100);
                    }
                    if (drainError != null) {
                        output.writeBytes("ERROR ImageReader: " + drainError.replace('\n', ' ') + "\n");
                        output.flush();
                        continue;
                    }
                    if (latestFrame == null) {
                        output.writeBytes("ERROR timed out waiting for an ImageReader frame\n");
                        output.flush();
                        continue;
                    }
                    frame = latestFrame;
                    sequence = frameSequence;
                }
                output.writeBytes("FRAME " + sequence + " " + WIDTH + " " + HEIGHT + " " + frame.length + "\n");
                output.write(frame);
                output.flush();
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
}
