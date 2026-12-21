import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.List;

public final class ApricotHierarchy {
    private static final java.util.HashMap<String, Method> METHODS = new java.util.HashMap<>();

    private static Method method(Class<?> type, String name, Class<?>... args) throws Exception {
        String key = type.getName() + "#" + name + java.util.Arrays.toString(args);
        Method cached = METHODS.get(key);
        if (cached == null) {
            cached = type.getMethod(name, args);
            METHODS.put(key, cached);
        }
        return cached;
    }

    private static Object call(Object target, String name) throws Exception {
        return method(target.getClass(), name).invoke(target);
    }

    private static Object call(Object target, String name, int index) throws Exception {
        return method(target.getClass(), name, int.class).invoke(target, index);
    }

    private static String attr(Object value) {
        return value == null ? "" : value.toString().replace("&", "&amp;")
            .replace("\"", "&quot;").replace("<", "&lt;").replace(">", "&gt;");
    }

    private static void node(Object node, StringBuilder xml, int depth) throws Exception {
        if (node == null || depth > 80) {
            return;
        }
        try {
            Class<?> rectClass = Class.forName("android.graphics.Rect");
            Object rect = rectClass.getConstructor().newInstance();
            method(node.getClass(), "getBoundsInScreen", rectClass).invoke(node, rect);
            xml.append("<node text=\"").append(attr(call(node, "getText")))
                .append("\" resource-id=\"").append(attr(call(node, "getViewIdResourceName")))
                .append("\" class=\"").append(attr(call(node, "getClassName")))
                .append("\" package=\"").append(attr(call(node, "getPackageName")))
                .append("\" content-desc=\"").append(attr(call(node, "getContentDescription")))
                .append("\" enabled=\"").append(call(node, "isEnabled"))
                .append("\" clickable=\"").append(call(node, "isClickable"))
                .append("\" scrollable=\"").append(call(node, "isScrollable"))
                .append("\" bounds=\"[").append(rectClass.getField("left").getInt(rect))
                .append(',').append(rectClass.getField("top").getInt(rect))
                .append("][").append(rectClass.getField("right").getInt(rect))
                .append(',').append(rectClass.getField("bottom").getInt(rect))
                .append("]\">\n");
            if (xml.length() > MAX_BYTES) throw new IOException("Hierarchy exceeds 8 MiB");
            int children = (Integer) call(node, "getChildCount");
            for (int i = 0; i < children; i++) {
                node(call(node, "getChild", i), xml, depth + 1);
            }
            xml.append("</node>\n");
        } finally {
            call(node, "recycle");
        }
    }

    private static long now() {
        return System.nanoTime();
    }

    private static long micros(long before, long after) {
        return (after - before) / 1000;
    }

    private static Object serviceInfo(Object automation) throws Exception {
        Object info = call(automation, "getServiceInfo");
        Field flags = info.getClass().getField("flags");
        flags.setInt(info, flags.getInt(info) | 0x40 | 0x10);
        return info;
    }

    private static String dump(Object automation, int display) throws Exception {
        Object all = call(automation, "getWindowsOnAllDisplays");
        List<?> windows = (List<?>) call(all, "get", display);
        if (windows == null || windows.isEmpty()) {
            throw new IllegalStateException("No accessibility windows on display " + display);
        }
        StringBuilder xml = new StringBuilder("<hierarchy>\n");
        for (Object window : windows) {
            try {
                node(call(window, "getRoot"), xml, 0);
            } finally {
                call(window, "recycle");
            }
        }
        return xml.append("</hierarchy>\n").toString();
    }

    private static final int MAX_BYTES = 8 * 1024 * 1024;
    private static final int MAX_HEADER = 256;

    private static final class Result {
        String xml;
        String error;
        boolean broken;
        long setup, connect, config, tree, disconnect;
    }

    // Only the process, reflection lookups and looper survive a request. UiAutomation
    // registration is shared by Android users; release it before the host sees a reply.
    private static Result snapshot(Thread thread, int display, String context) {
        Result r = new Result();
        long start = now(), mark = start;
        String stage = "setup";
        Object automation = null;
        try {
            Class<?> type = Class.forName("android.app.UiAutomation");
            Object connection = Class.forName("android.app.UiAutomationConnection")
                    .getConstructor().newInstance();
            automation = type.getConstructor(Class.forName("android.os.Looper"),
                    Class.forName("android.app.IUiAutomationConnection"))
                    .newInstance(call(thread, "getLooper"), connection);
            stage = "connect";
            r.setup = micros(mark, mark = now());
            call(automation, "connect");
            r.connect = micros(mark, mark = now());
            stage = "dump";
            Object info = serviceInfo(automation);
            method(type, "setServiceInfo", info.getClass()).invoke(automation, info);
            r.config = micros(mark, mark = now());
            r.xml = dump(automation, display);
            r.tree = micros(mark, now());
        } catch (Exception e) {
            r.error = failure(context, stage, start, e);
        } finally {
            if (automation != null) {
                mark = now();
                try {
                    call(automation, "disconnect");
                } catch (Exception e) {
                    if (r.error == null) r.error = failure(context, "disconnect", start, e);
                    r.broken = true;
                }
                r.disconnect = micros(mark, now());
            }
        }
        return r;
    }

    private static String failure(String context, String stage, long start, Exception e) {
        return "[hierarchy.error] " + context + " stage=" + stage
                + " elapsed_ns=" + (now() - start) + " error=" + e;
    }

    private static String readHeader(InputStream input) throws IOException {
        StringBuilder header = new StringBuilder();
        for (;;) {
            int b = input.read();
            if (b == -1 && header.length() == 0) return null;
            if (b == '\n') return header.toString();
            if (b < 32 || b > 126 || header.length() >= MAX_HEADER - 1) {
                throw new IOException("Truncated, non-ASCII or oversized hierarchy request");
            }
            header.append((char) b);
        }
    }

    private static void serve(Thread thread, int display, int worker, int user, String context)
            throws Exception {
        InputStream input = new BufferedInputStream(System.in);
        // PrintStream swallows write failures. Use the raw stdout file descriptor instead.
        OutputStream out = new BufferedOutputStream(new FileOutputStream(FileDescriptor.out));
        String owner = worker + " " + user + " " + display;
        out.write(("READY 1 " + owner + "\n").getBytes(StandardCharsets.US_ASCII));
        out.flush();
        String header;
        while ((header = readHeader(input)) != null) {
            String[] fields = header.split(" ", -1);
            if (fields.length != 5 || !fields[0].equals("DUMP") || !fields[1].matches("[0-9]{1,20}")
                    || !fields[2].equals(String.valueOf(worker)) || !fields[3].equals(String.valueOf(user))
                    || !fields[4].equals(String.valueOf(display))) {
                throw new IOException("Invalid hierarchy request for " + context);
            }
            Long.parseUnsignedLong(fields[1]); // Reject IDs outside the u64 domain before DUMP.
            Result r = snapshot(thread, display, context);
            byte[] data = r.error == null ? r.xml.getBytes(StandardCharsets.UTF_8) : null;
            if (data != null && data.length > MAX_BYTES) {
                r.error = "[hierarchy.error] " + context + " stage=dump error=XML exceeds 8 MiB";
            }
            if (r.error != null) {
                String msg = r.error.length() > 2048 ? r.error.substring(0, 2048) : r.error;
                data = msg.getBytes(StandardCharsets.UTF_8);
            }
            String prefix = "RESULT " + fields[1] + " " + owner + (r.error == null ? " OK " : " ERR ")
                    + data.length + " " + r.setup + " " + r.connect + " " + r.config + " "
                    + r.tree + " " + r.disconnect + " " + (r.error == null ? r.xml.length() : 0) + "\n";
            out.write(prefix.getBytes(StandardCharsets.US_ASCII));
            out.write(data);
            out.flush();
            if (r.broken) return;
        }
    }

    public static void main(String[] args) throws Exception {
        int display = Integer.parseInt(args[0]);
        String context = "display_id=" + display + " worker_id=" + (args.length > 1 ? args[1] : "?")
                + " user_id=" + (args.length > 2 ? args[2] : "?");
        Thread thread = (Thread) Class.forName("android.os.HandlerThread")
                .getConstructor(String.class).newInstance("apricot-ui");
        thread.start();
        try {
            if (args.length == 4 && "serve".equals(args[3])) {
                serve(thread, display, Integer.parseInt(args[1]), Integer.parseInt(args[2]), context);
            } else {
                Result r = snapshot(thread, display, context);
                if (r.error != null) {
                    System.err.println(r.error);
                    throw new IllegalStateException("Hierarchy request failed");
                }
                System.out.print(r.xml);
                if (args.length > 3 && "timed".equals(args[3])) {
                    System.err.printf(java.util.Locale.ROOT,
                            "[hierarchy.split] setup_us=%d connect_us=%d config_us=%d tree_us=%d disconnect_us=%d chars=%d%n",
                            r.setup, r.connect, r.config, r.tree, r.disconnect, r.xml.length());
                }
            }
        } finally {
            call(thread, "quitSafely");
        }
    }
}
