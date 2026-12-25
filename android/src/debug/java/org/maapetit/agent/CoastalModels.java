package org.maapetit.agent;

import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import android.content.res.AssetManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.List;
import java.util.Locale;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Coordinates use the 1280 by 720 center viewport from android/coastal.py. */
public final class CoastalModels implements AutoCloseable {
    private static final int W = 1280, H = 720;
    private static final Rect SOURCE = new Rect(128, 0, 1152, 576);
    private static final Rect VIEW = new Rect(0, 0, W, H);
    private final Bitmap scene = Bitmap.createBitmap(W, H, Bitmap.Config.ARGB_8888);
    private final Canvas canvas = new Canvas(scene);
    private final Paint filter = new Paint(Paint.FILTER_BITMAP_FLAG);
    private final int[] pixels = new int[W * H];
    private final Model fish, reticle;
    private final Template[] templates;
    private boolean closed;

    private static final class Model implements AutoCloseable {
        final OrtSession session;
        final String name;
        final FloatBuffer input;
        final long[] shape;

        Model(AssetManager assets, String path, int width, int height) throws IOException, OrtException {
            shape = new long[]{1, 3, height, width};
            input = ByteBuffer.allocateDirect(3 * width * height * Float.BYTES)
                    .order(ByteOrder.nativeOrder()).asFloatBuffer();
            try (InputStream stream = assets.open(path);
                 OrtSession.SessionOptions options = new OrtSession.SessionOptions()) {
                ByteArrayOutputStream data = new ByteArrayOutputStream();
                byte[] chunk = new byte[16384];
                for (int n; (n = stream.read(chunk)) != -1;) data.write(chunk, 0, n);
                session = OrtEnvironment.getEnvironment().createSession(data.toByteArray(), options);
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
            session.close();
        }
    }

    public CoastalModels(AssetManager assets) throws IOException, OrtException {
        templates = loadTemplates(assets);
        fish = new Model(assets, "fish_det.onnx", 640, 384);
        try {
            reticle = new Model(assets, "reticle_cls.onnx", 96, 96);
        } catch (IOException | OrtException | RuntimeException error) {
            fish.close();
            throw error;
        }
    }

    @Override public synchronized void close() throws OrtException {
        if (closed) return;
        closed = true;
        try {
            fish.close();
        } finally {
            reticle.close();
        }
    }

    public synchronized JSONObject detect(Bitmap frame) throws OrtException, JSONException {
        Detection detection = detectTyped(frame);
        JSONArray fish = new JSONArray();
        for (Box box : detection.fish()) fish.put(box.json());
        Reticle reticle = detection.reticle();
        return new JSONObject().put("fish", fish)
                .put("reticle", reticle == null ? JSONObject.NULL : reticle.json());
    }

    /** Boxes are nearest first. A missing reticle is null. */
    record Detection(List<Box> fish, Reticle reticle) {}

    synchronized Detection detectTyped(Bitmap frame) throws OrtException {
        if (closed) throw new IllegalStateException("CoastalModels closed");
        if (frame.getWidth() != 1280 || frame.getHeight() != 576)
            throw new IllegalArgumentException("Expected a 1280x576 frame");
        canvas.drawBitmap(frame, SOURCE, VIEW, filter);
        scene.getPixels(pixels, 0, W, 0, 0, W, H);
        return new Detection(detectFish(), detectReticle());
    }

    private static int channel(int color, int shift) {
        return (color >>> shift) & 255;
    }

    // A 2:1 linear resize averages four pixels. The 192x144 classifier crop
    // instead uses area weights 2:1 then 1:2 on consecutive pairs of rows.
    private void resize(Model model, int cx, int cy) {
        boolean crop = model == reticle;
        int width = crop ? 96 : 640;
        int height = crop ? 96 : 360;
        FloatBuffer dst = model.input;
        dst.clear();
        for (int shift = 16; shift >= 0; shift -= 8) {
            if (!crop) for (int i = 0; i < 12 * width; i++) dst.put(114f / 255);
            for (int y = 0; y < height; y++) {
                int row = crop ? cy - 72 + y * 3 / 2 : 2 * y;
                int top = clamp(row, H) * W, bottom = clamp(row + 1, H) * W;
                int weight = crop && y % 2 == 0 ? 2 : 1;
                for (int x = 0; x < width; x++) {
                    int col = crop ? cx - 96 + 2 * x : 2 * x;
                    int left = clamp(col, W), right = clamp(col + 1, W);
                    int a = channel(pixels[top + left], shift) + channel(pixels[top + right], shift);
                    int b = channel(pixels[bottom + left], shift) + channel(pixels[bottom + right], shift);
                    int value = crop ? (int) Math.rint((weight * a + (3 - weight) * b) / 6.0)
                                     : (a + b + 2) / 4;
                    dst.put(value * (1f / 255));
                }
            }
            if (!crop) for (int i = 0; i < 12 * width; i++) dst.put(114f / 255);
        }
    }

    private static int clamp(int i, int limit) {
        return Math.max(0, Math.min(i, limit - 1));
    }

    record Box(float x, float y, float w, float h, float score, boolean gold) {
        boolean overlaps(Box other) {
            float dx = Math.min(x + w, other.x + other.w) - Math.max(x, other.x);
            float dy = Math.min(y + h, other.y + other.h) - Math.max(y, other.y);
            float intersection = Math.max(0, dx) * Math.max(0, dy);
            return intersection > 0.45f * (w * h + other.w * other.h - intersection);
        }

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

    private List<Box> detectFish() throws OrtException {
        resize(fish, 0, 0);
        FloatBuffer output = fish.run();
        final int n = 5040; // [1, 6, 5040] center xy, width, height, normal and gold scores
        if (output.remaining() != 6 * n) throw new IllegalStateException("Unexpected fish_det output");
        ArrayList<Box> candidates = new ArrayList<>();
        for (int i = 0; i < n; i++) {
            float normal = output.get(4 * n + i), gold = output.get(5 * n + i);
            float score = Math.max(normal, gold);
            if (!(score > 0.28f)) continue;
            float cx = 2 * output.get(i), cy = 2 * (output.get(n + i) - 12);
            float hw = output.get(2 * n + i), hh = output.get(3 * n + i);
            float x = Math.max(0, Math.min(W - 1, cx - hw));
            float y = Math.max(0, Math.min(H - 1, cy - hh));
            float w = Math.max(1, Math.min(W, cx + hw)) - x;
            float h = Math.max(1, Math.min(H, cy + hh)) - y;
            if (w > 0 && h > 0) candidates.add(new Box(x, y, w, h, score, gold > normal));
        }
        candidates.sort(Comparator.comparingDouble(Box::score).reversed());
        ArrayList<Box> kept = new ArrayList<>();
        next: for (Box box : candidates) {
            for (Box previous : kept) if (box.overlaps(previous)) continue next;
            kept.add(box);
        }
        // Apply the gold threshold and viewport limits after class-agnostic NMS.
        kept.sort(Comparator.comparingDouble(Box::distance));
        kept.removeIf(box -> (box.gold && box.score < 0.35) || box.cy() < 65 || box.cy() > 595);
        return Collections.unmodifiableList(kept);
    }

    private static final int TEMPLATE_WIDTH = 30, TEMPLATE_HEIGHT = 36;

    private static Template[] loadTemplates(AssetManager assets) throws IOException {
        double[] scales = {0.80, 0.88, 0.96, 1, 1.08, 1.16};
        String[] paths = {"cast_bobber_miss.png", "cast_bobber_hit.png"};
        Template[] templates = new Template[paths.length * scales.length];
        int index = 0;
        for (String path : paths) {
            int[] pattern = loadPattern(assets, path);
            for (double scale : scales) templates[index++] = new Template(pattern, scale);
        }
        return templates;
    }

    private static int[] loadPattern(AssetManager assets, String path) throws IOException {
        try (InputStream stream = assets.open(path)) {
            Bitmap bitmap = BitmapFactory.decodeStream(stream);
            if (bitmap == null) throw new IOException("Cannot decode " + path);
            try {
                if (bitmap.getWidth() != TEMPLATE_WIDTH || bitmap.getHeight() != TEMPLATE_HEIGHT)
                    throw new IOException("Expected a 30x36 template in " + path);
                int[] pattern = new int[TEMPLATE_WIDTH * TEMPLATE_HEIGHT];
                bitmap.getPixels(pattern, 0, TEMPLATE_WIDTH, 0, 0, TEMPLATE_WIDTH, TEMPLATE_HEIGHT);
                // Quantize grayscale to the original four-bit levels before interpolation.
                for (int i = 0; i < pattern.length; i++)
                    pattern[i] = Math.min(15, (channel(pattern[i], 0) + 5) / 11);
                return pattern;
            } finally {
                bitmap.recycle();
            }
        }
    }

    private static final class Template {
        final int width, height, offset, minRadius, maxRadius;
        final int[] weights;
        final double mean, norm;

        Template(int[] pattern, double scale) {
            width = (int) Math.rint(TEMPLATE_WIDTH * scale);
            height = (int) Math.rint(TEMPLATE_HEIGHT * scale);
            offset = (int) Math.rint(8 * scale);
            minRadius = (int) Math.rint(48 * scale);
            maxRadius = (int) Math.rint(72 * scale);
            weights = new int[width * height];
            int sum = 0, squares = 0;
            for (int i = 0; i < weights.length; i++) {
                double x = Math.max(0, (i % width + 0.5) * TEMPLATE_WIDTH / width - 0.5);
                double y = Math.max(0, (i / width + 0.5) * TEMPLATE_HEIGHT / height - 0.5);
                int left = (int) x, top = (int) y;
                int right = Math.min(left + 1, TEMPLATE_WIDTH - 1);
                int bottom = Math.min(top + 1, TEMPLATE_HEIGHT - 1);
                double dx = x - left, dy = y - top;
                double a = sample(pattern, left, top) * (1 - dx) + sample(pattern, right, top) * dx;
                double b = sample(pattern, left, bottom) * (1 - dx) + sample(pattern, right, bottom) * dx;
                int value = (int) Math.round(10 * (a * (1 - dy) + b * dy));
                weights[i] = value;
                sum += value;
                squares += value * value;
            }
            mean = (double) sum / weights.length;
            norm = squares - mean * sum;
        }

        private static int sample(int[] pattern, int x, int y) {
            return pattern[y * TEMPLATE_WIDTH + x];
        }

        double correlation(int[] hp, int center) {
            int start = center - height / 2 * W - width / 2;
            int sum = 0, squares = 0, dot = 0, k = 0;
            for (int y = 0; y < height; y++) {
                int row = start + y * W;
                for (int x = 0; x < width; x++) {
                    int v = hp[row + x];
                    sum += v;
                    squares += v * v;
                    dot += v * weights[k++];
                }
            }
            double variance = squares - (double) sum * sum / weights.length;
            return variance > 0 ? (dot - mean * sum) / Math.sqrt(variance * norm) : 0;
        }
    }

    private final int[] highpass = new int[W * H];
    private final float[] small = new float[W * H / 4];
    private final float[] blurred = new float[W * H / 4];
    private final float[] ring = new float[W * H];
    private final boolean[] red = new boolean[W * H];

    private static boolean hud(int x, int y) {
        return y < 90 || (y >= 633 && x < 192) || (y >= 515 && x >= 1150);
    }

    private void prepareReticle() {
        for (int y = 0; y < H; y++) {
            for (int x = 0; x < W; x++) {
                int i = y * W + x;
                int r = channel(pixels[i], 16), g = channel(pixels[i], 8), b = channel(pixels[i], 0);
                int v = Math.max(r, Math.max(g, b));
                int delta = v - Math.min(r, Math.min(g, b));
                int s = v == 0 ? 0 : (255 * delta + v / 2) / v;
                red[i] = !hud(x, y) && v == r && v >= 150 && s >= 120 && 30 * Math.abs(g - b) <= 8.5 * delta;
                ring[i] = Math.max(0, v - 0.35f * s);
                int p = (y / 2) * (W / 2) + x / 2;
                float white = Math.max(0, v - 0.45f * s);
                if ((x & 1) == 0 && (y & 1) == 0) small[p] = white * 0.25f;
                else small[p] += white * 0.25f;
                highpass[i] = Math.round(white * 100);
            }
        }
        // whiteness_highpass downsamples by two before the separable sigma-2.5 blur.
        blur(small, blurred, 1);
        blur(blurred, small, W / 2);
        for (int y = 0; y < H; y++) {
            int row = y / 2 * (W / 2);
            int other = clamp(y / 2 + (y % 2 == 0 ? -1 : 1), H / 2) * (W / 2);
            for (int x = 0; x < W; x++) {
                int i = y * W + x;
                int a = x / 2, b = clamp(a + (x % 2 == 0 ? -1 : 1), W / 2);
                float bg = (9 * small[row + a] + 3 * (small[row + b] + small[other + a])
                        + small[other + b]) / 16;
                highpass[i] = hud(x, y) ? 0 : Math.max(0, (int) (highpass[i] / 100f - bg));
            }
        }
    }

    private static final float[] GAUSSIAN = new float[21];
    static {
        float sum = 0;
        for (int i = -10; i <= 10; i++)
            sum += GAUSSIAN[i + 10] = (float) Math.exp(-i * i / 12.5);
        for (int i = 0; i < GAUSSIAN.length; i++) GAUSSIAN[i] /= sum;
    }

    private static void blur(float[] src, float[] dst, int step) {
        int limit = step == 1 ? W / 2 : H / 2;
        for (int i = 0; i < src.length; i++) {
            int pos = step == 1 ? i % (W / 2) : i / (W / 2);
            float sum = 0;
            for (int k = -10; k <= 10; k++) {
                int p = Math.abs(pos + k);
                if (p >= limit) p = 2 * limit - 2 - p;
                sum += src[i + (p - pos) * step] * GAUSSIAN[k + 10];
            }
            dst[i] = sum;
        }
    }

    private boolean stroke(int start, int step, int count) {
        for (int k = 0; k < count; k++)
            if (highpass[start + k * step] >= 24) return true;
        return false;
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

    private Reticle detectReticle() throws OrtException {
        prepareReticle();
        int best = 0;
        Template matchTemplate = null;
        double score = 0.56;
        // Gate full correlations on the dark bobber interior, bright sides and stem.
        for (int y = 90; y < H - 21; y++) {
            for (int x = 18; x < W - 18; x++) {
                int i = y * W + x;
                if (highpass[i] > 20 || !stroke(i - 13, 1, 7) || !stroke(i + 6, 1, 7)
                        || !stroke(i - 17 * W, W, 8)) continue;
                for (Template t : templates) {
                    double match = t.correlation(highpass, i);
                    if (match >= score) {
                        best = i;
                        score = match;
                        matchTemplate = t;
                    }
                }
            }
        }
        if (matchTemplate != null) {
            int cx = best % W, cy = best / W + matchTemplate.offset;
            State state = ringState(cx, cy, matchTemplate);
            if (state != null || score >= 0.72) {
                Reticle result = classify(cx, cy, score, state, false);
                if (result != null) return result;
            }
        }
        return redReticle();
    }

    private static int point(double x, double y) {
        return clamp((int) Math.rint(y), H) * W + clamp((int) Math.rint(x), W);
    }

    private static final double[] COS = new double[72], SIN = new double[72];
    static {
        for (int i = 0; i < 72; i++) {
            COS[i] = Math.cos(i * Math.PI / 36);
            SIN[i] = Math.sin(i * Math.PI / 36);
        }
    }

    private State ringState(int cx, int cy, Template template) {
        int offset = template.offset;
        double best = 0;
        int coverage = 0, transitions = 0;
        float median = 0;
        float[] contrasts = new float[72];
        for (int rx = template.minRadius; rx < template.maxRadius; rx += 2) {
            for (int step = 6; step <= 10; step++) {
                double aspect = step * 0.08;
                int count = 0, changes = 0;
                boolean first = false, previous = false;
                double total = 0;
                for (int i = 0; i < 72; i++) {
                    double dx = COS[i], dy = SIN[i] * aspect;
                    float peak = 0;
                    for (int r = rx - 2; r <= rx + 2; r++)
                        peak = Math.max(peak, ring[point(cx + r * dx, cy + r * dy)]);
                    float contrast = peak - ring[point(cx + rx * 0.72 * dx, cy + rx * 0.72 * dy)];
                    total += contrast;
                    contrasts[i] = contrast;
                    boolean on = contrast >= 32 && peak >= 145;
                    if (on) count++;
                    if (i == 0) first = on;
                    else if (on != previous) changes++;
                    previous = on;
                }
                if (total > best) {
                    best = total;
                    coverage = count;
                    transitions = changes + (first == previous ? 0 : 1);
                    java.util.Arrays.sort(contrasts);
                    median = (contrasts[35] + contrasts[36]) / 2;
                }
            }
        }
        if (coverage < 22 || best < 22 * 72) return null;
        int bright = 0;
        for (int y = cy - offset - 12; y <= cy - offset + 12; y++)
            for (int x = cx - 12; x <= cx + 12; x++) {
                int color = pixels[y * W + x];
                int r = channel(color, 16), g = channel(color, 8), b = channel(color, 0);
                int v = Math.max(r, Math.max(g, b));
                if (v >= 200 && Math.min(r, Math.min(g, b)) * 255 >= v * 125) bright++;
            }
        return (coverage >= 42 && transitions <= 10) || (coverage >= 36 && transitions <= 6)
                || (transitions <= 10 && bright >= 170 && median >= 65) ? State.HIT : State.MISS;
    }

    private Reticle classify(int cx, int cy, double score, State state, boolean invalid)
            throws OrtException {
        resize(reticle, cx, cy);
        FloatBuffer logits = reticle.run();
        if (logits.remaining() != LABELS.length) throw new IllegalStateException("Unexpected reticle_cls output");
        int best = 0;
        for (int i = 1; i < LABELS.length; i++) if (logits.get(i) > logits.get(best)) best = i;
        double sum = 0;
        for (int i = 0; i < LABELS.length; i++) sum += Math.exp(logits.get(i) - logits.get(best));
        double confidence = 1 / sum;
        Label label = LABELS[best];
        if (invalid) {
            if (label != Label.RED || confidence < 0.70) return null;
            state = State.RED;
        } else if (state == null) {
            if (confidence < 0.85 || (label != Label.MISS && label != Label.SOLID)) return null;
            state = label == Label.SOLID ? State.HIT : State.MISS;
        } else {
            if (label == Label.NONE && confidence >= 0.80) return null;
            if (label == Label.MISS && confidence >= 0.50) state = State.MISS;
            if (label == Label.SOLID && confidence >= 0.72) state = State.HIT;
            if (label == Label.RED && confidence >= 0.78) state = State.RED;
        }
        return new Reticle(cx, cy, state, state == State.RED ? confidence : score, label, confidence);
    }

    // Reuse the high-pass buffer as a flood-fill queue once white matching is done.
    private Reticle redReticle() throws OrtException {
        int[] queue = highpass;
        boolean[] mask = red;
        for (int i = 0; i < mask.length; i++) ring[i] = mask[i] ? 1 : 0;
        for (int i = 0; i < mask.length; i++) {
            if (!mask[i]) continue;
            int left = i % W, right = left, top = i / W, bottom = top;
            queue[0] = i;
            mask[i] = false;
            int size = 1;
            for (int head = 0; head < size; head++) {
                int x = queue[head] % W, y = queue[head] / W;
                left = Math.min(left, x);
                right = Math.max(right, x);
                top = Math.min(top, y);
                bottom = Math.max(bottom, y);
                for (int row = Math.max(0, y - 4); row <= Math.min(H - 1, y + 4); row++)
                    for (int col = Math.max(0, x - 4); col <= Math.min(W - 1, x + 4); col++) {
                        int p = row * W + col;
                        if (mask[p]) {
                            mask[p] = false;
                            queue[size++] = p;
                        }
                    }
            }
            int w = right - left + 9, h = bottom - top + 9;
            if (size < 90 || size > 2200 || w < 42 || w > 130 || h < 32 || h > 115
                    || w < 0.85 * h || w > 1.68 * h || size < 0.032 * w * h || size > 0.34 * w * h) continue;
            double x = left - 4 + w * 0.5, y = top - 4 + h * 0.5;
            int cx = (int) Math.rint(x), cy = (int) Math.rint(y);
            int center = 0, outer = 0, inner = 0;
            for (int dy = -10; dy <= 10; dy++)
                for (int dx = -12; dx <= 12; dx++) center += ring[point(cx + dx, cy + dy)];
            if (center < 6) continue;
            for (int j = 0; j < 72; j += 2) {
                double dx = 0.4 * w * COS[j], dy = 0.4 * h * SIN[j];
                inner += ring[point(x + dx * 0.52, y + dy * 0.52)];
                int hits = 0;
                for (int a = -2; a <= 2; a++)
                    for (int b = -2; b <= 2; b++) hits += ring[point(x + dx + a, y + dy + b)];
                if (hits > 0) outer++;
            }
            if (outer >= 11 && inner <= 9) {
                Reticle result = classify(cx, cy, 0, null, true);
                if (result != null) return result;
            }
        }
        return null;
    }
}
