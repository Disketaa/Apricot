// Desktop-JVM harness for ApricotDisplay.toRgba(): conversion correctness and
// benchmarking on representative 374x806 frames. Not bundled into apricot-ui.jar.
//
//   javac -d target/android-tools-test android-tools/ApricotDisplay.java android-tools/ApricotDisplayConversionTest.java
//   java -cp target/android-tools-test ApricotDisplayConversionTest
import java.io.BufferedReader;
import java.io.BufferedInputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.InputStreamReader;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.Random;

public final class ApricotDisplayConversionTest {
    private static final int WIDTH = 374;
    private static final int HEIGHT = 806;

    public static final class FakePlane {
        private final ByteBuffer buffer;
        private final int pixelStride;
        private final int rowStride;

        public FakePlane(ByteBuffer buffer, int pixelStride, int rowStride) {
            this.buffer = buffer;
            this.pixelStride = pixelStride;
            this.rowStride = rowStride;
        }

        public ByteBuffer getBuffer() {
            return buffer;
        }

        public int getPixelStride() {
            return pixelStride;
        }

        public int getRowStride() {
            return rowStride;
        }
    }

    public static final class FakeImage {
        private final int width;
        private final int height;
        private final FakePlane[] planes;
        private final int dataPosition;

        public FakeImage(int width, int height, FakePlane[] planes, int dataPosition) {
            this.width = width;
            this.height = height;
            this.planes = planes;
            this.dataPosition = dataPosition;
        }

        public int getWidth() {
            return width;
        }

        public int getHeight() {
            return height;
        }

        public FakePlane[] getPlanes() {
            return planes;
        }

        public void close() {
            // The desktop test buffers are GC-managed.
        }

        // A real ImageReader hands out a fresh buffer per acquired image; the
        // harness reuses frames, so rewind to simulate a fresh acquire.
        public void rewind() {
            planes[0].buffer.position(dataPosition);
        }
    }

    // Verbatim copy of the pre-optimization conversion, as the equivalence oracle.
    private static byte[] legacyToRgba(Object image) throws Exception {
        int width = ((Integer) image.getClass().getMethod("getWidth").invoke(image)).intValue();
        int height = ((Integer) image.getClass().getMethod("getHeight").invoke(image)).intValue();
        Object planes = image.getClass().getMethod("getPlanes").invoke(image);
        Object plane = java.lang.reflect.Array.get(planes, 0);
        ByteBuffer buffer = (ByteBuffer) plane.getClass().getMethod("getBuffer").invoke(plane);
        int pixelStride = ((Integer) plane.getClass().getMethod("getPixelStride").invoke(plane)).intValue();
        int rowStride = ((Integer) plane.getClass().getMethod("getRowStride").invoke(plane)).intValue();
        if (pixelStride < 4) {
            throw new IllegalStateException("Unexpected ImageReader pixel stride: " + pixelStride);
        }
        byte[] rgba = new byte[width * height * 4];
        for (int y = 0; y < height; y++) {
            int source = y * rowStride;
            int destination = y * width * 4;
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

    // Builds a plane whose backing buffer starts at dataPosition; rowStride may
    // add padding per row. The limit ends right after the final row, so no
    // trailing padding beyond the last row's pixels is assumed.
    private static FakeImage image(byte[] data, int rowStride, int lastRowBytes,
            int pixelStride, int dataPosition) {
        int rows = rowStride * (HEIGHT - 1) + lastRowBytes;
        ByteBuffer buffer = ByteBuffer.allocate(dataPosition + rows);
        buffer.position(dataPosition);
        buffer.put(data, 0, rows);
        buffer.position(dataPosition);
        return new FakeImage(WIDTH, HEIGHT, new FakePlane[] {
                new FakePlane(buffer, pixelStride, rowStride),
        }, dataPosition);
    }

    private static byte[] sampleData(int rows, long seed) {
        Random random = new Random(seed);
        byte[] data = new byte[rows];
        for (int i = 0; i < data.length; i++) {
            data[i] = (byte) random.nextInt(256);
        }
        return data;
    }

    private interface Conversion {
        byte[] convert(Object image) throws Exception;
    }

    private static void check(String name, Conversion legacy, Conversion current) throws Exception {
        // Representative stride shapes: tightly packed rows, padded rows and a
        // 6-byte-per-pixel non-standard stride. Position zero keeps the legacy
        // oracle comparable; shifted positions are covered separately below.
        int[] pixelStrides = {4, 6};
        long seed = 0;
        for (int pixelStride : pixelStrides) {
            int rowBytes = WIDTH * pixelStride;
            int[] rowStrides = {rowBytes, rowBytes + 8};
            for (int rowStride : rowStrides) {
                byte[] data = sampleData(rowStride * (HEIGHT - 1) + rowBytes, seed++);
                Object frame = image(data, rowStride, rowBytes, pixelStride, 0);
                byte[] expected = legacy.convert(frame);
                byte[] actual = current.convert(frame);
                if (!Arrays.equals(expected, actual)) {
                    throw new AssertionError("Conversion mismatch: " + name
                            + " rowStride=" + rowStride
                            + " pixelStride=" + pixelStride);
                }
            }
        }
        System.out.println("ok " + name);
    }

    private static void benchmark(String name, Conversion conversion) throws Exception {
        int rowBytes = WIDTH * 4;
        int[] shapes = {rowBytes, rowBytes + 8};
        FakeImage[] frames = new FakeImage[shapes.length];
        for (int i = 0; i < shapes.length; i++) {
            frames[i] = image(sampleData(shapes[i] * (HEIGHT - 1) + rowBytes, 1000 + i),
                    shapes[i], rowBytes, 4, 0);
        }
        for (int warmup = 0; warmup < 50; warmup++) {
            frames[warmup % frames.length].rewind();
            conversion.convert(frames[warmup % frames.length]);
        }
        int iterations = 300;
        long best = Long.MAX_VALUE;
        for (int round = 0; round < 5; round++) {
            long start = System.nanoTime();
            for (int i = 0; i < iterations; i++) {
                FakeImage frame = frames[i % frames.length];
                frame.rewind();
                conversion.convert(frame);
            }
            best = Math.min(best, (System.nanoTime() - start) / iterations);
        }
        System.out.printf("%s: %d us/frame (best of 5 rounds x %d frames)%n",
                name, best / 1000, iterations);
    }

    public static void main(String[] args) throws Exception {
        Conversion legacy = ApricotDisplayConversionTest::legacyToRgba;
        Conversion current = ApricotDisplay::toRgba;

        check("legacy vs current equivalence", legacy, current);

        // The current implementation honors a non-zero buffer position; the
        // legacy oracle read from absolute index zero.
        int rowBytes = WIDTH * 4;
        byte[] data = sampleData(rowBytes * HEIGHT, 42);
        byte[] shifted = current.convert(image(data, rowBytes, rowBytes, 4, 32));
        if (shifted.length != data.length) {
            throw new AssertionError("Unexpected output size");
        }
        for (int i = 0; i < data.length; i++) {
            if (shifted[i] != data[i]) {
                throw new AssertionError("Shifted buffer position read the wrong bytes at " + i);
            }
        }
        System.out.println("ok non-zero buffer position is honored");

        benchmark("legacy conversion", legacy);
        benchmark("current conversion", current);

        demandTrackerChecks();
        observationSocketChecks();

        // Regression: toRgba() must throw on unrecoverable per-frame geometry
        // so the drain thread can distinguish recoverable conversion failures
        // from terminal ImageReader failures.
        conversionFailureChecks();
    }

    // Verifies that toRgba() rejects bad per-frame geometry with exceptions
    // (recoverable by the drain loop) rather than silently producing bad output.
    private static void conversionFailureChecks() throws Exception {
        int rowBytes = WIDTH * 4;
        Conversion convert = ApricotDisplay::toRgba;

        // pixelStride < 4 must be rejected.
        byte[] tiny = new byte[rowBytes * HEIGHT];
        Arrays.fill(tiny, (byte) 1);
        Object badStride = image(tiny, rowBytes, rowBytes, 2, 0);
        try {
            convert.convert(badStride);
            throw new AssertionError("pixelStride=2 must throw IllegalStateException");
        } catch (IllegalStateException expected) {
            if (!expected.getMessage().contains("pixel stride")) {
                throw new AssertionError("Wrong message: " + expected.getMessage());
            }
        }
        System.out.println("ok toRgba rejects pixelStride < 4");

        // Buffer underflow: announced length exceeds available bytes.
        ByteBuffer smallBuffer = ByteBuffer.allocate(rowBytes * (HEIGHT - 1)); // missing last row
        smallBuffer.put(sampleData(smallBuffer.capacity(), 99));
        smallBuffer.position(0);
        Object truncated = new FakeImage(WIDTH, HEIGHT, new FakePlane[] {
                new FakePlane(smallBuffer, 4, rowBytes),
        }, 0);
        try {
            convert.convert(truncated);
            throw new AssertionError("Truncated buffer must throw");
        } catch (Exception expected) {
            // BufferUnderflowException or IndexOutOfBoundsException: either is
            // a recoverable per-frame failure.
        }
        System.out.println("ok toRgba rejects truncated buffer");

        // Valid geometry must succeed.
        byte[] good = new byte[rowBytes * HEIGHT];
        Arrays.fill(good, (byte) 7);
        Object valid = image(good, rowBytes, rowBytes, 4, 0);
        byte[] result = convert.convert(valid);
        if (result.length != good.length) {
            throw new AssertionError("Unexpected output size: " + result.length);
        }
        for (int i = 0; i < result.length; i++) {
            if (result[i] != 7) {
                throw new AssertionError("Wrong pixel at " + i);
            }
        }
        System.out.println("ok toRgba converts valid geometry");
    }

    public static final class FakeReader {
        final ConcurrentLinkedQueue<FakeImage> frames = new ConcurrentLinkedQueue<>();

        public FakeImage acquireLatestImage() {
            FakeImage image = frames.poll();
            FakeImage newer;
            while ((newer = frames.poll()) != null) {
                image = newer;
            }
            return image;
        }

        void supply(int color) {
            byte[] data = new byte[WIDTH * HEIGHT * 4];
            Arrays.fill(data, (byte) color);
            frames.add(image(data, WIDTH * 4, WIDTH * 4, 4, 0));
        }
    }

    private static String request(DataInputStream rx, DataOutputStream tx,
            String command, int pixel) throws Exception {
        tx.writeBytes(command + "\n");
        tx.flush();
        StringBuilder head = new StringBuilder();
        for (int c; (c = rx.read()) != '\n';) {
            if (c == -1) throw new AssertionError("Unexpected socket EOF after " + command);
            head.append((char) c);
        }
        String header = head.toString();
        if (header.startsWith("FRAME ")) {
            byte[] frame = new byte[Integer.parseInt(header.split(" ")[4])];
            rx.readFully(frame);
            if (frame.length != 0 && (frame[0] & 255) != pixel) {
                throw new AssertionError("Unexpected frame after " + command + ": " + header);
            }
        }
        return header;
    }

    private static String frameHeader(long sequence, int length) {
        return "FRAME " + sequence + " " + WIDTH + " " + HEIGHT + " " + length;
    }

    private static void expect(String actual, String expected) {
        if (!expected.equals(actual)) throw new AssertionError("Expected " + expected + ", got " + actual);
    }

    private static void awaitStats(DataInputStream rx, DataOutputStream tx, String prefix) throws Exception {
        long deadline = System.nanoTime() + 2_000_000_000L;
        while (!request(rx, tx, "stats", -1).startsWith(prefix)) {
            if (System.nanoTime() >= deadline) throw new AssertionError("Missing counters " + prefix);
            Thread.sleep(5);
        }
    }

    private static void observationSocketChecks() throws Exception {
        FakeReader reader = new FakeReader();
        Method acquire = FakeReader.class.getMethod("acquireLatestImage");
        Method drain = ApricotDisplay.class.getDeclaredMethod("drainImages", Object.class, Method.class);
        drain.setAccessible(true);
        Method handle = ApricotDisplay.class.getDeclaredMethod("handleCommand", String.class, DataOutputStream.class);
        handle.setAccessible(true);
        FutureTask<Void> producer = new FutureTask<>(() -> {
            drain.invoke(null, reader, acquire);
            return null;
        });
        Thread producerThread = new Thread(producer, "test-real-image-drain");
        producerThread.setDaemon(true);
        producerThread.start();
        int bytes = WIDTH * HEIGHT * 4;
        try (ServerSocket server = new ServerSocket(0, 1, InetAddress.getLoopbackAddress());
                Socket channel = new Socket(InetAddress.getLoopbackAddress(), server.getLocalPort());
                Socket peer = server.accept()) {
            channel.setSoTimeout(3500);
            FutureTask<Void> handler = new FutureTask<>(() -> {
                BufferedReader lines = new BufferedReader(new InputStreamReader(peer.getInputStream(), "UTF-8"));
                DataOutputStream responses = new DataOutputStream(peer.getOutputStream());
                for (String line; (line = lines.readLine()) != null;) handle.invoke(null, line, responses);
                return null;
            });
            Thread handlerThread = new Thread(handler, "test-real-display-handler");
            handlerThread.setDaemon(true);
            handlerThread.start();
            DataInputStream rx = new DataInputStream(new BufferedInputStream(channel.getInputStream()));
            DataOutputStream tx = new DataOutputStream(channel.getOutputStream());

            reader.supply(31);
            expect(request(rx, tx, "latest 0", 31), frameHeader(1, bytes));
            reader.supply(47);
            awaitStats(rx, tx, "STATS 2 1 ");
            // Old capture actually waits; no more renders arrive, so it
            // returns A although the device has already acquired B.
            long started = System.nanoTime();
            expect(request(rx, tx, "capture", 31), frameHeader(1, bytes));
            long oldMillis = (System.nanoTime() - started) / 1_000_000;

            expect(request(rx, tx, "observe start", -1), "OBSERVING 2");
            reader.supply(31);
            awaitStats(rx, tx, "STATS 3 2 ");
            expect(request(rx, tx, "observe snapshot 2", 31), frameHeader(3, bytes) + " 3");
            reader.supply(47);
            awaitStats(rx, tx, "STATS 4 3 ");
            expect(request(rx, tx, "observe snapshot 3", 47), frameHeader(4, bytes) + " 4");
            started = System.nanoTime();
            expect(request(rx, tx, "observe snapshot 4", -1), frameHeader(4, 0) + " 4");
            long idleMicros = (System.nanoTime() - started) / 1000;
            expect(request(rx, tx, "observe stop", -1), "OBSERVATION_STOPPED");
            expect(request(rx, tx, "observe snapshot 4", -1), "ERROR ImageReader: observation expired or stopped");

            expect(request(rx, tx, "observe start", -1), "OBSERVING 4");
            Field tracker = ApricotDisplay.class.getDeclaredField("tracker");
            tracker.setAccessible(true);
            synchronized (ApricotDisplay.class) {
                DemandTracker actual = (DemandTracker) tracker.get(null);
                actual.startObservation(System.nanoTime() - 2, 1);
            }
            expect(request(rx, tx, "observe snapshot 4", -1), "ERROR ImageReader: observation expired or stopped");
            reader.supply(63);
            awaitStats(rx, tx, "STATS 5 3 ");
            channel.shutdownOutput();
            handler.get(2, TimeUnit.SECONDS);
            System.out.println("ok real display socket A then B then silence, stop, expiry: old="
                    + oldMillis + " ms, unchanged snapshot=" + idleMicros + " us");
        }
    }

    // Deterministic regression checks for the demand-driven conversion gate:
    // acquired frames are always counted, RGBA conversion happens only for the
    // initial frame and while armed, and publishing consumes the arm one-shot.
    private static void demandTrackerChecks() {
        DemandTracker tracker = new DemandTracker();

        if (!tracker.shouldConvert()) {
            throw new AssertionError("Initial frame must convert without a demand");
        }
        long first = tracker.onAcquired();
        if (first != 1) {
            throw new AssertionError("First acquired frame must have sequence 1");
        }
        tracker.onPublished(first, 1_000);
        if (tracker.publishedSequence() != 1) {
            throw new AssertionError("Published sequence must follow the acquired frame");
        }
        if (tracker.shouldConvert()) {
            throw new AssertionError("Frames after the initial publish must not convert while disarmed");
        }

        // Acquired without demand: counted, not published.
        if (tracker.onAcquired() != 2 || tracker.publishedSequence() != 1) {
            throw new AssertionError("Undemanded frames must be counted but not published");
        }

        tracker.arm();
        if (!tracker.shouldConvert()) {
            throw new AssertionError("An armed request must convert the next frame");
        }
        long third = tracker.onAcquired();
        tracker.onPublished(third, 2_000);
        if (tracker.publishedSequence() != 3) {
            throw new AssertionError("Published sequence must track the converted frame");
        }
        if (tracker.shouldConvert()) {
            throw new AssertionError("Publishing must consume the arm one-shot");
        }

        // Disarm is idempotent and keeps the gate closed.
        tracker.disarm();
        if (tracker.shouldConvert()) {
            throw new AssertionError("Disarm must keep conversion off");
        }

        String[] stats = tracker.stats().split(" ");
        if (!"STATS".equals(stats[0]) || !"3".equals(stats[1]) || !"2".equals(stats[2])
                || !"3000".equals(stats[3])) {
            throw new AssertionError("Unexpected stats line: " + tracker.stats());
        }
        System.out.println("ok demand tracker gating and stats");
    }
}
