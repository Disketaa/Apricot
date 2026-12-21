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

    public static void main(String[] args) throws Exception {
        int display = Integer.parseInt(args[0]);
        String context = "display_id=" + display + " worker_id=" + (args.length > 1 ? args[1] : "?")
                + " user_id=" + (args.length > 2 ? args[2] : "?");
        boolean timed = args.length > 3 && "timed".equals(args[3]);
        long start = now();
        long setupDone = start;
        long connectDone = start;
        long configureDone = start;
        long treeDone = start;
        int length = 0;
        String stage = "setup";
        Class<?> handlerThread = Class.forName("android.os.HandlerThread");
        Thread thread = (Thread) handlerThread.getConstructor(String.class).newInstance("apricot-ui");
        thread.start();
        Object automation = null;
        long disconnectStart;
        try {
            Class<?> type = Class.forName("android.app.UiAutomation");
            Object connection = Class.forName("android.app.UiAutomationConnection")
                    .getConstructor().newInstance();
            automation = type.getConstructor(Class.forName("android.os.Looper"),
                    Class.forName("android.app.IUiAutomationConnection"))
                    .newInstance(call(thread, "getLooper"), connection);
            stage = "connect";
            setupDone = now();
            call(automation, "connect");
            connectDone = now();
            stage = "dump";
            Object info = serviceInfo(automation);
            method(type, "setServiceInfo", info.getClass()).invoke(automation, info);
            configureDone = now();
            String xml = dump(automation, display);
            treeDone = now();
            length = xml.length();
            System.out.print(xml);
        } catch (Exception error) {
            System.err.println("[hierarchy.error] " + context + " stage=" + stage
                    + " elapsed_ns=" + (now() - start) + " error=" + error);
            throw error;
        } finally {
            disconnectStart = now();
            try {
                if (automation != null) {
                    call(automation, "disconnect");
                }
            } finally {
                call(thread, "quitSafely");
            }
        }
        if (timed) {
            System.err.printf(java.util.Locale.ROOT,
                    "[hierarchy.split] setup_us=%d connect_us=%d config_us=%d tree_us=%d disconnect_us=%d chars=%d%n",
                    micros(start, setupDone), micros(setupDone, connectDone),
                    micros(connectDone, configureDone), micros(configureDone, treeDone),
                    micros(disconnectStart, now()), length);
        }
    }
}
