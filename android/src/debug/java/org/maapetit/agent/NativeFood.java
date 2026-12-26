package org.maapetit.agent;

import static java.nio.charset.StandardCharsets.UTF_8;
import static org.maapetit.agent.CoastalModels.asset;

import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import android.content.res.AssetManager;
import com.sun.jna.Callback;
import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;
import java.nio.ByteOrder;
import java.util.Collections;
import java.util.function.Consumer;
import org.json.JSONObject;

/** Only transports frames and touches. The synchronous Rust job owns all decisions. */
final class NativeFood {
    interface Frame extends Callback { int take(int delay, Pointer pixels, int length); }
    interface Swipe extends Callback { int input(int x, int y, int u, int v, int ms, int hold); }
    interface Progress extends Callback { void update(int slot, int checked); }
    interface Network extends Callback { int run(Pointer input, int width, Pointer output, int count); }
    interface Agent extends Library {
        int maapetit_food_run_v1(byte[] input, int len, byte[] output, int capacity,
                Pointer model, Network network, Frame frame, Swipe swipe, Progress progress);
    }
    private static final Agent API = Native.load("petit_agent", Agent.class);
    private final TouchGame game;
    private final CoastalCore core;
    private final Consumer<String> report;
    private volatile boolean failed;
    private final ShopTrace trace;

    NativeFood(TouchGame game, CoastalCore core, Consumer<String> report, ShopTrace trace) {
        this.trace = trace;
        this.game = game;
        this.core = core;
        this.report = report;
    }

    private int capture(int delay, Pointer pixels, int length) {
        if (failed || length != core.pixels().length) return 0;
        try {
            game.delay(delay);
            game.read(core);
            pixels.write(0, core.pixels(), 0, length);
            return 1;
        } catch (RuntimeException e) {
            failed = true;
            return 0;
        }
    }

    private int input(int x, int y, int u, int v, int ms, int hold) {
        if (failed) return 0;
        try {
            if (trace != null) trace.add(core.pixels(), x, y, v);
            if (x == u && y == v && hold == 0) game.tap(x, y, ms);
            else game.swipe(x, y, u, v, ms, hold);
            return 1;
        } catch (java.io.IOException | RuntimeException e) {
            failed = true;
            return 0;
        }
    }

    private JSONObject invoke(byte[] input, Pointer model, Network network) throws Exception {
        byte[] output = new byte[1024 * 1024];
        int size = API.maapetit_food_run_v1(input, input.length, output, output.length, model, network,
                this::capture, this::input, (slot, checked) -> report.accept("slot=" + slot + " checked=" + checked));
        if (size <= 0 || size > output.length) throw new IllegalStateException("料理任务数据无效");
        JSONObject result = new JSONObject(new String(output, 0, size, UTF_8));
        report.accept("foodProfile=" + result.getJSONObject("profile"));
        if (result.has("error")) throw new IllegalStateException(result.getString("error"));
        return result.getJSONObject("inventory");
    }

    JSONObject run(AssetManager assets, JSONObject request) throws Exception {
        byte[] data = request.put("keys", new String(asset(assets, "keys.txt"), UTF_8))
                .put("recipes", new String(asset(assets, "recipes.tsv"), UTF_8)).toString().getBytes(UTF_8);
        if (BuildConfig.PETIT_REC) {
            try (var model = new NativeModel(asset(assets, "rec.petit"), NativeModel.TEXT_LINE, 3, null)) {
                return invoke(data, model.handle(), null);
            }
        }
        // Uncompiled development APKs can use the stock recognition model.
        OrtEnvironment env = OrtEnvironment.getEnvironment();
        try (var options = new OrtSession.SessionOptions();
             var session = env.createSession(asset(assets, "rec.onnx"), options)) {
            String name = session.getInputNames().iterator().next();
            return invoke(data, null, (input, width, output, count) -> {
                var tensor = input.getByteBuffer(0, 3L * 48 * width * Float.BYTES)
                        .order(ByteOrder.nativeOrder()).asFloatBuffer();
                try (var x = OnnxTensor.createTensor(env, tensor, new long[]{1, 3, 48, width});
                     var results = session.run(Collections.singletonMap(name, x))) {
                    var scores = ((OnnxTensor) results.get(0)).getFloatBuffer();
                    if (scores.remaining() != count) return 0;
                    output.getByteBuffer(0, (long) count * Float.BYTES).order(ByteOrder.nativeOrder())
                            .asFloatBuffer().put(scores);
                    return 1;
                } catch (OrtException | RuntimeException e) {
                    failed = true;
                    return 0;
                }
            });
        }
    }
}
