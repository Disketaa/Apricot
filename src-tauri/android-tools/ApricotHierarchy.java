import java.lang.reflect.Field;
import java.util.List;

public final class ApricotHierarchy {
    private static Object call(Object target, String method) throws Exception {
        return target.getClass().getMethod(method).invoke(target);
    }

    private static Object call(Object target, String method, int index) throws Exception {
        return target.getClass().getMethod(method, int.class).invoke(target, index);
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
            node.getClass().getMethod("getBoundsInScreen", rectClass).invoke(node, rect);
            xml.append("<node text=\"").append(attr(call(node, "getText")))
                .append("\" resource-id=\"").append(attr(call(node, "getViewIdResourceName")))
                .append("\" class=\"").append(attr(call(node, "getClassName")))
                .append("\" package=\"").append(attr(call(node, "getPackageName")))
                .append("\" content-desc=\"").append(attr(call(node, "getContentDescription")))
                .append("\" enabled=\"").append(call(node, "isEnabled"))
                .append("\" clickable=\"").append(call(node, "isClickable"))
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

    public static void main(String[] args) throws Exception {
        int display = Integer.parseInt(args[0]);
        String context = "display_id=" + display + " worker_id=" + (args.length > 1 ? args[1] : "?")
            + " user_id=" + (args.length > 2 ? args[2] : "?")
            + " request_id=" + (args.length > 3 ? args[3] : "?")
            + " pid=" + Class.forName("android.os.Process").getMethod("myPid").invoke(null);
        long start = System.nanoTime();
        String stage = "setup";
        Class<?> handlerThread = Class.forName("android.os.HandlerThread");
        Thread thread = (Thread) handlerThread.getConstructor(String.class).newInstance("apricot-ui");
        thread.start();
        Object automation = null;
        try {
            Class<?> type = Class.forName("android.app.UiAutomation");
            Object connection = Class.forName("android.app.UiAutomationConnection")
                .getConstructor().newInstance();
            automation = type.getConstructor(Class.forName("android.os.Looper"),
                Class.forName("android.app.IUiAutomationConnection"))
                .newInstance(call(thread, "getLooper"), connection);
            stage = "connect";
            System.err.println("[hierarchy.diag] " + context + " stage=connect_start ns=" + System.nanoTime());
            call(automation, "connect");
            System.err.println("[hierarchy.diag] " + context + " stage=connect_done ns=" + System.nanoTime());
            stage = "dump";
            Object info = call(automation, "getServiceInfo");
            Field flags = info.getClass().getField("flags");
            flags.setInt(info, flags.getInt(info) | 0x40 | 0x10);
            type.getMethod("setServiceInfo", info.getClass()).invoke(automation, info);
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
            System.out.print(xml.append("</hierarchy>\n"));
            System.err.println("[hierarchy.diag] " + context + " stage=dump_done ns=" + System.nanoTime());
        } finally {
            System.err.println("[hierarchy.diag] " + context + " stage=" + stage
                + " elapsed_ns=" + (System.nanoTime() - start) + " disconnect_start_ns=" + System.nanoTime());
            try {
                if (automation != null) {
                    call(automation, "disconnect");
                }
            } finally {
                call(thread, "quitSafely");
                System.err.println("[hierarchy.diag] " + context + " stage=disconnect_done ns=" + System.nanoTime());
            }
        }
    }
}
