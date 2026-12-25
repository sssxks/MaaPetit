package org.maapetit.agent;

import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import android.content.res.AssetManager;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.Map;

/** Reads a vertical stack of left-hand catch notifications from one catch. */
public final class CatchReader implements AutoCloseable {
    private static final int WIDTH = 240, ROW = 90;
    private static final int OCR_HEIGHT = 48, MAX_WIDTH = WIDTH * 2;
    private final OrtSession session;
    private final String inputName;
    private final Map<String, String> catalog = new HashMap<>();
    private final ArrayList<String> keys;
    private final Bitmap scaled = Bitmap.createBitmap(MAX_WIDTH, OCR_HEIGHT, Bitmap.Config.ARGB_8888);
    private final Canvas canvas = new Canvas(scaled);
    private final Paint filter = new Paint(Paint.FILTER_BITMAP_FLAG);
    private final Rect source = new Rect(), target = new Rect();
    private final int[] pixels = new int[MAX_WIDTH * OCR_HEIGHT];
    private final FloatBuffer input = ByteBuffer.allocateDirect(3 * pixels.length * Float.BYTES)
            .order(ByteOrder.nativeOrder()).asFloatBuffer();
    private boolean closed;

    public CatchReader(AssetManager assets) throws IOException, OrtException {
        for (String name : lines(assets, "fish_names.txt")) {
            if (!name.isEmpty()) catalog.put(simplify(name), name);
        }
        keys = lines(assets, "keys.txt");
        keys.add(0, ""); // CTC blank
        keys.add(" ");
        try (InputStream stream = assets.open("rec.onnx");
             OrtSession.SessionOptions options = new OrtSession.SessionOptions()) {
            ByteArrayOutputStream data = new ByteArrayOutputStream();
            byte[] chunk = new byte[16384];
            for (int n; (n = stream.read(chunk)) != -1;) data.write(chunk, 0, n);
            session = OrtEnvironment.getEnvironment().createSession(data.toByteArray(), options);
        }
        inputName = session.getInputNames().iterator().next();
    }

    private static ArrayList<String> lines(AssetManager assets, String path) throws IOException {
        ArrayList<String> lines = new ArrayList<>();
        try (BufferedReader reader = new BufferedReader(
                new InputStreamReader(assets.open(path), StandardCharsets.UTF_8))) {
            for (String line; (line = reader.readLine()) != null;) lines.add(line);
        }
        return lines;
    }

    // Subset of zh_text.TRAD_TO_SIMP whose targets occur in ALL_KNOWN_FISH_NAMES.
    private static String simplify(String text) {
        String traditional = "亞單囉圖寫寶帶擬東條槍機橫櫻淺滿潛烏燈燭獅異紅紋細絲綠綫線繩羅翹腳蓋藍藥豬貍費躉車軍軟過醜鈍鉆銀銼錦鑷鑽閃間陰陽雙雲電頭額馬鬆魚魨鮃鮍鮪鮭鯉鯛鯧鯷鯽鰉鰍鰓鰟鰨鰩鰭鰺鰻鱂鱈鱒鱔鱖鱗鱧鱷鱸鴛鴦鸚麗黃點龍";
        String simplified = "亚单罗图写宝带拟东条枪机横樱浅满潜乌灯烛狮异红纹细丝绿线线绳罗翘脚盖蓝药猪狸费趸车军软过丑钝钻银锉锦镊钻闪间阴阳双云电头额马松鱼鲀鲆鲏鲔鲑鲤鲷鲳鳀鲫鳇鳅鳃鳑鳎鳐鳍鲹鳗鳉鳕鳟鳝鳜鳞鳢鳄鲈鸳鸯鹦丽黄点龙";
        StringBuilder result = new StringBuilder(text);
        for (int i = 0; i < text.length(); i++) {
            int index = traditional.indexOf(text.charAt(i));
            if (index >= 0) result.setCharAt(i, simplified.charAt(index));
        }
        return result.toString();
    }

    /** Each row votes at most once. Reject conflicting confirmations and isolated hits. */
    public synchronized String read(Bitmap sheet) throws OrtException {
        if (closed) throw new IllegalStateException("CatchReader closed");
        if (sheet.getWidth() != WIDTH || sheet.getHeight() % ROW != 0)
            throw new IllegalArgumentException("Expected stacked 240x90 toast crops");
        Map<String, Integer> votes = new HashMap<>();
        String confirmed = null;
        for (int top = 0; top < sheet.getHeight(); top += ROW) {
            if (!locate(sheet, top)) continue;
            String name = recognize(sheet);
            if (name == null || votes.merge(name, 1, Integer::sum) != 2) continue;
            if (confirmed != null) return null;
            confirmed = name;
        }
        return confirmed;
    }

    // The toast slides horizontally. Find the rightmost run of white strokes in
    // the text band, bridging spaces between glyphs but stopping before the icon.
    private boolean locate(Bitmap sheet, int top) {
        sheet.getPixels(pixels, 0, WIDTH, 0, top + 44, WIDTH, 17);
        int right = 0, left = 0;
        for (int x = WIDTH - 1; x >= -6; x--) {
            int white = 0;
            if (x >= 0) {
                for (int i = x; i < 17 * WIDTH; i += WIDTH) {
                    int p = pixels[i];
                    if (((p >> 16) & 255) > 170 && ((p >> 8) & 255) > 170 && (p & 255) > 170)
                        white++;
                }
            }
            if (white >= 2) {
                if (right == 0) right = x + 1;
                left = x;
            } else if (right != 0 && left - x >= 6) {
                if (right - left >= 24) {
                    if (left < 5 || right > WIDTH - 5) return false;
                    source.set(left - 5, top + 40, right + 5, top + 64);
                    return true;
                }
                right = 0;
            }
        }
        return false;
    }

    private String recognize(Bitmap sheet) throws OrtException {
        int width = source.width() * 2;
        target.set(0, 0, width, OCR_HEIGHT);
        canvas.drawBitmap(sheet, source, target, filter);
        scaled.getPixels(pixels, 0, width, 0, 0, width, OCR_HEIGHT);
        // PaddleOCR expects planar BGR in [-1, 1].
        input.clear();
        for (int shift = 0; shift <= 16; shift += 8) {
            for (int i = 0; i < width * OCR_HEIGHT; i++)
                input.put(((pixels[i] >> shift) & 255) / 127.5f - 1);
        }
        input.flip();
        long[] shape = {1, 3, OCR_HEIGHT, width};
        try (OnnxTensor tensor = OnnxTensor.createTensor(OrtEnvironment.getEnvironment(), input, shape);
             OrtSession.Result result = session.run(Collections.singletonMap(inputName, tensor))) {
            OnnxTensor output = (OnnxTensor) result.get(0);
            if (output.getInfo().getShape()[2] != keys.size())
                throw new IllegalStateException("OCR keys do not match rec.onnx");
            return decode(output.getFloatBuffer());
        }
    }

    private String decode(FloatBuffer scores) {
        StringBuilder text = new StringBuilder();
        int previous = 0, count = 0;
        float total = 0;
        while (scores.hasRemaining()) {
            int best = 0;
            float probability = scores.get();
            for (int i = 1; i < keys.size(); i++) {
                float score = scores.get();
                if (score > probability) {
                    best = i;
                    probability = score;
                }
            }
            if (best != 0 && best != previous) {
                if (probability < 0.6f) return null;
                total += probability;
                count++;
                text.append(keys.get(best));
            }
            previous = best;
        }
        // A missing glyph can turn a long name into a different valid species.
        if (count == 0 || total < 0.8f * count || Math.abs(count * 16 - (source.width() - 10)) > 7)
            return null;
        return catalog.get(simplify(text.toString()));
    }

    @Override public synchronized void close() throws OrtException {
        if (closed) return;
        closed = true;
        scaled.recycle();
        session.close();
    }
}
