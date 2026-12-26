package org.maapetit.agent;

import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import android.content.res.AssetManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.os.SystemClock;
import com.sun.jna.Library;
import com.sun.jna.Native;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Coordinates use the 1280 by 720 center viewport from petit_hud::desktop_view. */
public final class CoastalModels implements AutoCloseable {
    private static final int W = 1280, H = 720;
    interface Agent extends Library {
        int maapetit_fish_boxes_v1(float[] input, int length, float[] out, int capacity);
        int maapetit_fish_heading_v1(int[] bgra, int length, int width, int height);
        int maapetit_reticle_decide_v1(int state, int label, double confidence);
    }

    private static final Agent API = Native.load("petit_agent", Agent.class);
    private static final int BOX_FIELDS = 6;
    private float[] boxes = new float[BOX_FIELDS * 16];
    private final int[] pixels = new int[W * H];
    private int[] crop;
    enum Search { FULL, AUTO, FAST }
    private final Fish fish, search;
    private final ReticleClassifier reticle;
    private final Search policy;
    private long lastFullScan;
    private final CoastalCore.Finder finder;
    private final ExecutorService aimWorker;
    private final int[] aimPixels;
    private boolean closed;

    interface Fish extends AutoCloseable {
        int detect(int[] pixels, float[] boxes) throws OrtException;
        String finishProfile() throws IOException, OrtException;
        @Override void close() throws OrtException;
    }

    static byte[] asset(AssetManager assets, String path) throws IOException {
        try (InputStream stream = assets.open(path)) {
            ByteArrayOutputStream data = new ByteArrayOutputStream();
            byte[] chunk = new byte[16384];
            for (int n; (n = stream.read(chunk)) != -1;) data.write(chunk, 0, n);
            return data.toByteArray();
        }
    }

    private static class Model implements AutoCloseable {
        final OrtSession session;
        // Closing SessionOptions unloads custom libraries. Keep the callbacks
        // alive through the last inference and session destruction.
        final OrtSession.SessionOptions options;
        final String name;
        final FloatBuffer input;
        final long[] shape;

        Model(AssetManager assets, String path, int width, int height, ScanOptions tuning, String profile) throws IOException, OrtException {
            shape = new long[]{1, 3, height, width};
            input = ByteBuffer.allocateDirect(3 * width * height * Float.BYTES)
                    .order(ByteOrder.nativeOrder()).asFloatBuffer();
            options = new OrtSession.SessionOptions();
            try {
                if (BuildConfig.FISH_LOOKUP && path.startsWith("fish_"))
                    options.registerCustomOpLibrary("libpetit_lookup.so");
                if (profile != null) options.enableProfiling(profile);
                tuning.configureCpu(options, tuning.fishThreads());
                session = OrtEnvironment.getEnvironment().createSession(asset(assets, path), options);
            } catch (IOException | OrtException | RuntimeException | Error error) {
                options.close();
                throw error;
            }
            name = session.getInputNames().iterator().next();
        }

        FloatBuffer run() throws OrtException {
            input.rewind();
            try (OnnxTensor tensor = OnnxTensor.createTensor(OrtEnvironment.getEnvironment(), input, shape);
                 OrtSession.Result result = session.run(Collections.singletonMap(name, tensor))) {
                // getFloatBuffer copies the result before its native storage is released.
                return ((OnnxTensor) result.get(0)).getFloatBuffer();
            }
        }

        @Override public void close() throws OrtException {
            try {
                session.close();
            } finally {
                options.close();
            }
        }
    }

    private interface ReticleClassifier extends AutoCloseable {
        FloatBuffer classify(int[] pixels, int cx, int cy) throws OrtException;
        @Override void close() throws OrtException;
    }

    private static final class OrtReticle extends Model implements ReticleClassifier {
        OrtReticle(AssetManager assets, ScanOptions tuning) throws IOException, OrtException {
            super(assets, "reticle_cls.onnx", 96, 96, tuning, null);
        }

        @Override public FloatBuffer classify(int[] pixels, int cx, int cy) throws OrtException {
            CoastalCore.fillTensor(pixels, cx, cy, input);
            return run();
        }
    }

    private static final class NativeReticle extends NativeModel implements ReticleClassifier {
        private static final int ELEMENTS = 3 * 96 * 96;

        NativeReticle(AssetManager assets) throws IOException {
            super(asset(assets, "reticle_cls.petit"), RETICLE, 1, null);
        }

        @Override public FloatBuffer classify(int[] pixels, int cx, int cy) {
            var tensor = input(ELEMENTS).getByteBuffer(0, ELEMENTS * Float.BYTES);
            CoastalCore.fillTensor(pixels, cx, cy, tensor.order(ByteOrder.nativeOrder()).asFloatBuffer());
            return run(LABELS.length).getByteBuffer(0, LABELS.length * Float.BYTES)
                    .order(ByteOrder.nativeOrder()).asFloatBuffer();
        }
    }

    private static final class OrtFish extends Model implements Fish {
        private final float[] raw = new float[6 * 5040];

        OrtFish(AssetManager assets, String name, ScanOptions tuning, String profile) throws IOException, OrtException {
            super(assets, name + ".onnx", 640, 384, tuning, profile);
        }

        @Override public int detect(int[] pixels, float[] boxes) throws OrtException {
            CoastalCore.fillTensor(pixels, -1, -1, input);
            FloatBuffer output = run();
            if (output.remaining() != raw.length) throw new IllegalStateException("Unexpected fish output");
            output.get(raw);
            return API.maapetit_fish_boxes_v1(raw, raw.length, boxes, boxes.length / BOX_FIELDS);
        }

        @Override public String finishProfile() throws OrtException { return session.endProfiling(); }
    }

    private static Fish openFish(AssetManager assets, String name, ScanOptions tuning, String profile)
            throws IOException, OrtException {
        return BuildConfig.PETIT_FISH
                ? new NativeFish(asset(assets, name + ".petit"), tuning.fishThreads(), profile)
                : new OrtFish(assets, name, tuning, profile);
    }

    CoastalModels(AssetManager assets, ScanOptions tuning, String profile, Search policy) throws IOException, OrtException {
        this.policy = policy;
        aimWorker = tuning.parallel() ? Executors.newSingleThreadExecutor(r -> new Thread(r, "CoastalAim")) : null;
        aimPixels = aimWorker == null ? null : new int[pixels.length];
        boolean fastSearch = policy == Search.FAST || (policy == Search.AUTO
                && java.util.Arrays.asList(assets.list("")).contains(BuildConfig.PETIT_FISH ? "fish_search.petit" : "fish_search.onnx"));
        byte[] miss = loadPattern(assets, "cast_bobber_miss.png");
        byte[] hit = loadPattern(assets, "cast_bobber_hit.png");
        fish = openFish(assets, "fish_det", tuning, fastSearch ? null : profile);
        try {
            reticle = BuildConfig.PETIT_RETICLE ? new NativeReticle(assets) : new OrtReticle(assets, tuning);
            try {
                search = fastSearch ? openFish(assets, "fish_search", tuning, profile) : null;
                try {
                    finder = new CoastalCore.Finder(miss, hit);
                } catch (RuntimeException | LinkageError error) {
                    if (search != null) search.close();
                    throw error;
                }
            } catch (IOException | OrtException | RuntimeException | LinkageError error) {
                reticle.close();
                throw error;
            }
        } catch (IOException | OrtException | RuntimeException | LinkageError error) {
            fish.close();
            throw error;
        }
    }

    @Override public synchronized void close() throws OrtException {
        if (closed) return;
        closed = true;
        if (aimWorker != null) aimWorker.shutdown();
        try (fish; reticle; search; finder) {
            // All resources are owned by this instance.
        }
    }

    /** Boxes are nearest first. A missing reticle is null. */
    record Detection(List<Box> fish, Reticle reticle, int heading) {
        JSONObject json() throws JSONException {
            JSONArray boxes = new JSONArray();
            for (Box box : fish) boxes.put(box.json());
            return new JSONObject().put("fish", boxes)
                    .put("reticle", reticle == null ? JSONObject.NULL : reticle.json());
        }
    }

    private long fishNs, finderNs, labelNs, headingNs;
    private int proposals;

    synchronized int proposals() { return proposals; }

    Detection detect(CoastalCore core) throws OrtException {
        return detect(core, true);
    }

    Detection detect(CoastalCore core, boolean reticle) throws OrtException {
        return detect(core, reticle, reticle);
    }

    Detection splash(CoastalCore core) throws OrtException {
        return detect(core, false, true);
    }

    private synchronized Detection detect(CoastalCore core, boolean reticle, boolean direction)
            throws OrtException {
        if (closed) throw new IllegalStateException("CoastalModels closed");
        core.desktopView(pixels);
        finderNs = labelNs = 0;
        proposals = 0;
        CompletableFuture<Reticle> pending = null;
        if (reticle && aimWorker != null) {
            // JNA may copy primitive arrays back on return. Give each call
            // its own storage, with both derived from the same captured frame.
            System.arraycopy(pixels, 0, aimPixels, 0, pixels.length);
            pending = CompletableFuture.supplyAsync(() -> {
                try {
                    return detectReticle(aimPixels);
                } catch (OrtException e) {
                    throw new IllegalStateException("Reticle classification failed", e);
                }
            }, aimWorker);
        }
        long start = SystemClock.elapsedRealtimeNanos();
        List<Box> targets;
        Reticle ring = null;
        try {
            targets = detectFish(fish);
        } finally {
            fishNs = SystemClock.elapsedRealtimeNanos() - start;
            // Drain even on failure before another frame or close can reuse a model.
            if (pending != null) ring = pending.join();
        }
        if (reticle && pending == null) ring = detectReticle(pixels);
        long headingStart = SystemClock.elapsedRealtimeNanos();
        int heading = direction && targets.size() == 1 ? heading(targets.get(0)) : 0;
        headingNs = SystemClock.elapsedRealtimeNanos() - headingStart;
        return new Detection(targets, ring, heading);
    }

    // Crop the very same inference frame. Never send another full frame
    // across JNA or request a new capture while the rod is held.
    private int heading(Box box) {
        if (box.gold()) return 0;
        int x = (int) Math.rint(box.x()), y = (int) Math.rint(box.y());
        int w = (int) Math.rint(box.w()), h = (int) Math.rint(box.h());
        if (w < 1 || h < 1 || x < 0 || y < 0 || w > 192 || h > 160 || x > W - w || y > H - h) return 0;
        if (crop == null) crop = new int[192 * 160];
        for (int i = 0; i < h; ++i) {
            System.arraycopy(pixels, (y + i) * W + x, crop, i * w, w);
        }
        return API.maapetit_fish_heading_v1(crop, w * h * Integer.BYTES, w, h);
    }

    synchronized long headingUs() { return headingNs / 1000; }

    synchronized String aimTimings() {
        return " fishUs=" + fishNs / 1000 + " finderUs=" + finderNs / 1000 + " labelUs=" + labelNs / 1000;
    }

    // Segmentation and fish detection consume the exact same viewport.
    record Scan(byte[] mask, Detection detection, long viewAtNs, long submittedAtNs,
                long segmentedAtNs, long detectNs, boolean fast) {}

    synchronized Scan scan(CoastalCore core, CoastMask mask, boolean moving) throws Exception {
        if (closed) throw new IllegalStateException("CoastalModels closed");
        android.os.Trace.beginSection("MaaPetit.scan");
        try {
            core.desktopView(pixels);
            long view = android.os.SystemClock.elapsedRealtimeNanos();
            var pending = mask.segment(pixels);
            long start = android.os.SystemClock.elapsedRealtimeNanos();
            // Small silhouettes can disappear at half resolution. Refresh the
            // full view periodically and on every stationary confirmation.
            long now = android.os.SystemClock.uptimeMillis();
            boolean fast = moving && search != null && (policy == Search.FAST
                    || (lastFullScan != 0 && now - lastFullScan < 300));
            if (!fast) lastFullScan = now;
            Detection detection;
            android.os.Trace.beginSection(fast ? "MaaPetit.search" : "MaaPetit.fish");
            try {
                detection = new Detection(detectFish(fast ? search : fish), null, 0);
            } finally {
                android.os.Trace.endSection();
            }
            long detectNs = android.os.SystemClock.elapsedRealtimeNanos() - start;
            var result = pending.get();
            return new Scan(result.mask(), detection, view, start, result.completedNs(), detectNs, fast);
        } finally {
            android.os.Trace.endSection();
        }
    }

    String finishProfile() throws IOException, OrtException { return (search == null ? fish : search).finishProfile(); }

    record Box(float x, float y, float w, float h, float score, boolean gold) {
        double cx() { return Math.rint(x) + Math.max(1, Math.rint(w)) / 2; }
        double cy() { return Math.rint(y) + Math.max(1, Math.rint(h)) / 2; }
        double distance() { return Math.hypot(cx() - 640, cy() - 420); }

        JSONObject json() throws JSONException {
            int bw = Math.max(1, (int) Math.rint(w)), bh = Math.max(1, (int) Math.rint(h));
            return new JSONObject().put("cx", cx()).put("cy", cy())
                    .put("box", new JSONArray().put((int) Math.rint(x)).put((int) Math.rint(y)).put(bw).put(bh))
                    .put("area_px", Math.max(1, (int) Math.rint(bw * bh * 0.55)))
                    .put("confidence", Math.rint(score * 10000.0) / 10000)
                    .put("is_gold", gold).put("dist_to_player", distance());
        }
    }

    private List<Box> detectFish(Fish fish) throws OrtException {
        int count;
        while (true) {
            int capacity = boxes.length / BOX_FIELDS;
            count = fish.detect(pixels, boxes);
            if (count < 0) throw new IllegalStateException("Fish postprocessing failed");
            if (count <= capacity) break;
            boxes = new float[count * BOX_FIELDS];
        }
        ArrayList<Box> kept = new ArrayList<>(count);
        for (int i = 0; i < count * BOX_FIELDS; i += BOX_FIELDS) {
            kept.add(new Box(boxes[i], boxes[i + 1], boxes[i + 2], boxes[i + 3],
                    boxes[i + 4], boxes[i + 5] != 0));
        }
        return Collections.unmodifiableList(kept);
    }

    private static final int TEMPLATE_WIDTH = 30, TEMPLATE_HEIGHT = 36;

    private static byte[] loadPattern(AssetManager assets, String path) throws IOException {
        try (InputStream stream = assets.open(path)) {
            Bitmap bitmap = BitmapFactory.decodeStream(stream);
            if (bitmap == null) throw new IOException("Cannot decode " + path);
            try {
                if (bitmap.getWidth() != TEMPLATE_WIDTH || bitmap.getHeight() != TEMPLATE_HEIGHT)
                    throw new IOException("Expected a 30x36 template in " + path);
                byte[] gray = new byte[TEMPLATE_WIDTH * TEMPLATE_HEIGHT];
                for (int i = 0; i < gray.length; i++) {
                    gray[i] = (byte) bitmap.getPixel(i % TEMPLATE_WIDTH, i / TEMPLATE_WIDTH);
                }
                return gray;
            } finally {
                bitmap.recycle();
            }
        }
    }

    enum State { MISS, HIT, RED }
    enum Label { NONE, MISS, SOLID, RED }
    private static final Label[] LABELS = Label.values();

    record Reticle(int cx, int cy, State state, double score, Label label, double confidence) {
        JSONObject json() throws JSONException {
            return new JSONObject().put("cx", cx).put("cy", cy)
                    .put("state", state.name().toLowerCase(Locale.ROOT)).put("score", score)
                    .put("label", label.name().toLowerCase(Locale.ROOT)).put("confidence", confidence);
        }
    }

    private static State candidateState(int code) {
        return switch (code) {
            case 0 -> null;
            case 1 -> State.MISS;
            case 2 -> State.HIT;
            case 3 -> State.RED;
            default -> throw new IllegalStateException("Invalid candidate state");
        };
    }

    private Reticle detectReticle(int[] image) throws OrtException {
        long start = SystemClock.elapsedRealtimeNanos();
        int count = finder.find(image);
        proposals = count;
        long classified = SystemClock.elapsedRealtimeNanos();
        finderNs = classified - start;
        labelNs = 0;
        for (int i = 0; i < count; i++) {
            State state = candidateState(finder.state(i));
            Reticle result = classify(image, finder.x(i), finder.y(i), finder.score(i), state, state == State.RED);
            labelNs = SystemClock.elapsedRealtimeNanos() - classified;
            if (result != null) return result;
        }
        return null;
    }

    private Reticle classify(int[] image, int cx, int cy, double score, State state, boolean invalid)
            throws OrtException {
        FloatBuffer logits = reticle.classify(image, cx, cy);
        if (logits.remaining() != LABELS.length) throw new IllegalStateException("Unexpected reticle_cls output");
        int best = 0;
        for (int i = 1; i < LABELS.length; i++) if (logits.get(i) > logits.get(best)) best = i;
        double sum = 0;
        for (int i = 0; i < LABELS.length; i++) sum += Math.exp(logits.get(i) - logits.get(best));
        double confidence = 1 / sum;
        Label label = LABELS[best];
        int proposal = invalid ? 3 : state == null ? 0 : state.ordinal() + 1;
        state = candidateState(API.maapetit_reticle_decide_v1(proposal, best, confidence));
        if (state == null) return null;
        return new Reticle(cx, cy, state, state == State.RED ? confidence : score, label, confidence);
    }
}
