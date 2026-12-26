package org.maapetit.agent;

import android.app.Activity;
import android.app.Instrumentation;
import android.app.UiAutomation;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.os.Bundle;
import android.os.Debug;
import android.os.SystemClock;
import android.util.Log;
import java.io.File;
import java.util.Arrays;

/** Debug APK only. A single, explicitly requested field test. */
public final class CoastalRun extends Instrumentation {
    private Bundle args;

    @Override public void onCreate(Bundle arguments) {
        args = arguments == null ? new Bundle() : arguments;
        start();
    }

    @Override public void onStart() {
        Bundle result = new Bundle();
        int code = Activity.RESULT_OK;
        String mode = args.getString("mode", "probe");
        boolean field = mode.equals("probe") || mode.equals("cast") || mode.equals("patrol");
        CoastalCore core = new CoastalCore();
        try (CoastalModels models = new CoastalModels(getTargetContext().getAssets(), threads(), profile("fish"))) {
            String status = switch (mode) {
                case "probe", "cast", "patrol", "benchmark" -> live(core, models, mode, patrol(mode));
                case "sequence" -> {
                    File dir = new File(getTargetContext().getFilesDir(), "coastal-sequence");
                    try (var recording = new RecordedCast(dir, this::report)) {
                        yield drive(recording, core, models, null, null);
                    }
                }
                case "replay" -> replay(core, models);
                case "catches" -> replayCatches();
                default -> throw new IllegalArgumentException("Expected benchmark, probe, cast, patrol, replay, sequence or catches");
            };
            result.putString("result", status);
            if (field) remember(status);
        } catch (Exception | LinkageError e) {
            code = Activity.RESULT_CANCELED;
            result.putString("failure", Log.getStackTraceString(e));
            Log.e("MaaPetit", "Coastal test failed", e);
            if (field) remember(e instanceof IllegalStateException ? e.getMessage() : "启动失败，详见调试日志");
        }
        finish(code, result);
    }

    private NativeRun.Patrol patrol(String mode) {
        if ("patrol".equals(mode)) return new NativeRun.Patrol(limit("casts"), limit("seconds"), limit("meals"));
        if (args.containsKey("casts") || args.containsKey("seconds") || args.containsKey("meals"))
            throw new IllegalArgumentException("casts, seconds and meals require patrol mode");
        return null;
    }

    private int limit(String key) {
        if (!args.containsKey(key)) return 0; // Only omission selects the Rust default.
        String value = args.getString(key);
        int parsed = value != null && value.matches("[0-9]+") ? Integer.parseInt(value) : 0;
        if (parsed == 0) throw new IllegalArgumentException("Expected positive integer for " + key);
        return parsed;
    }

    private String profile(String model) {
        if (!"replay".equals(args.getString("mode")) || !"yes".equals(args.getString("operators"))) return null;
        return new File(getTargetContext().getCacheDir(), model).getAbsolutePath();
    }

    private int threads() {
        if (!"replay".equals(args.getString("mode")) && !"benchmark".equals(args.getString("mode"))) return 0;
        int count = Integer.parseInt(args.getString("threads", "0"));
        if (count < 0 || count > 8) throw new IllegalArgumentException("Expected 0 to 8 threads");
        return count;
    }

    private void remember(String message) {
        // finish() tears down the instrumentation process immediately.
        if (!getTargetContext().getSharedPreferences("coastal", 0)
                .edit().putLong("time", System.currentTimeMillis())
                .putString("mode", args.getString("mode", "probe"))
                .putString("last", message).commit()) {
            Log.w("MaaPetit", "Could not persist the field test result");
        }
    }

    private void report(String text) {
        Bundle progress = new Bundle();
        progress.putString("coastal", text);
        sendStatus(1, progress);
    }

    private String replay(CoastalCore core, CoastalModels models) throws Exception {
        File dir = new File(getTargetContext().getFilesDir(), "coastal-frames");
        boolean lossless = "png".equals(args.getString("format"));
        File[] files = dir.listFiles((d, name) -> (!lossless && name.endsWith(".jpg")) || name.endsWith(".frame.png"));
        if (files == null || files.length == 0) throw new IllegalArgumentException("Missing replay frames");
        Arrays.sort(files);
        boolean sample = "yes".equals(args.getString("profile"));
        if (sample) {
            File trace = new File(getTargetContext().getCacheDir(), "coastal.trace");
            Debug.startMethodTracingSampling(trace.getAbsolutePath(), 32 * 1024 * 1024, 5000);
        }
        try (var mask = "yes".equals(args.getString("scan"))
                ? new CoastMask(getTargetContext(), profile("shore")) : null) {
            String result = replayFrames(core, models, mask, files);
            if (profile("fish") != null) {
                report("fishProfile=" + models.finishProfile());
                if (mask != null) report("shoreProfile=" + mask.finishProfile());
            }
            return result;
        } finally {
            if (sample) Debug.stopMethodTracing();
        }
    }

    private String replayFrames(CoastalCore core, CoastalModels models, CoastMask mask, File[] files) throws Exception {
        for (File file : files) {
            Bitmap frame = BitmapFactory.decodeFile(file.getAbsolutePath());
            if (frame == null) throw new IllegalArgumentException(file.getName());
            try {
                long start = SystemClock.elapsedRealtimeNanos();
                int flags = core.observe(frame);
                long hud = SystemClock.elapsedRealtimeNanos();
                var scan = mask != null ? models.scan(core, mask) : null;
                long coast = scan != null ? scan.segmentedAtNs() : hud;
                boolean detect = mask != null || "yes".equals(args.getString("all")) || file.getName().startsWith("aim");
                var scene = scan != null ? scan.detection() : detect ? models.detect(core) : null;
                long end = SystemClock.elapsedRealtimeNanos();
                String predictions = "";
                if (scene != null) {
                    var result = scene.json();
                    result.put("hudUs", (hud - start) / 1000);
                    if (mask != null) result.put("shoreUs", (coast - hud) / 1000);
                    result.put("detectUs", (end - coast) / 1000);
                    if (scene.reticle() != null && scene.reticle().state() == CoastalModels.State.MISS) {
                        int[] point = CoastalCore.rodButton();
                        int[] drag = CoastalCore.drag(point[0], point[1], scene);
                        if (drag != null) result.put("drag", new org.json.JSONArray(drag));
                    }
                    predictions = result.toString();
                }
                report(file.getName() + " hud=" + flags + " " + predictions);
            } finally {
                frame.recycle();
            }
        }
        return files.length + " frames";
    }

    private String live(CoastalCore core, CoastalModels models, String mode,
            NativeRun.Patrol patrol) throws Exception {
        UiAutomation ui = getUiAutomation(UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        try (TouchGame game = new TouchGame(ui)) {
            if ("launcher".equals(args.getString("source"))) {
                // The previous activity may still be rotating or losing focus.
                SystemClock.sleep(1000);
                long deadline = SystemClock.uptimeMillis() + 5000;
                while (!game.inForeground() && SystemClock.uptimeMillis() < deadline) {
                    SystemClock.sleep(200);
                }
                game.requireGame();
                SystemClock.sleep(1200);
            }
            if ("benchmark".equals(mode)) {
                try (var mask = new CoastMask(getTargetContext())) {
                    return benchmark(game, core, models, mask);
                }
            }
            if ("probe".equals(mode)) {
                Bitmap frame = game.frame();
                try {
                    int flags = core.observe(frame);
                    var scene = models.detect(core);
                    report("hud=" + flags + " " + scene.json());
                    return "鱼影 " + scene.fish().size() + " 条，鱼竿" +
                            ((flags & CoastalCore.READY) != 0 ? "已就绪" : "未就绪");
                } finally {
                    frame.recycle();
                }
            }
            try (var mask = patrol != null ? new CoastMask(getTargetContext()) : null) {
                return drive(game, core, models, mask, patrol);
            }
        }
    }

    // Read-only. Same image path as patrol. No screenshot leaves the device.
    private String benchmark(TouchGame game, CoastalCore core, CoastalModels models, CoastMask mask)
            throws Exception {
        int frames = args.containsKey("frames") ? limit("frames") : 40;
        if (frames > 300) throw new IllegalArgumentException("Maximum 300 frames");
        boolean captureOnly = "yes".equals(args.getString("captureOnly"));
        StringBuilder rows = new StringBuilder();
        for (int i = -5; i < frames; ++i) {
            long cpuStart = android.os.Process.getElapsedCpuTime();
            android.os.Trace.beginSection("MaaPetit.capture");
            long read;
            try {
                Bitmap bitmap = game.frame();
                try {
                    core.read(bitmap);
                    read = SystemClock.elapsedRealtimeNanos();
                } finally {
                    bitmap.recycle();
                }
            } finally {
                android.os.Trace.endSection();
            }
            long cpuRead = android.os.Process.getElapsedCpuTime();
            var t = game.timing();
            core.hud();
            long hud = SystemClock.elapsedRealtimeNanos();
            android.os.Trace.beginSection("MaaPetit.scan");
            long shore;
            try {
                shore = captureOnly ? hud : models.scan(core, mask).segmentedAtNs();
            } finally {
                android.os.Trace.endSection();
            }
            long end = SystemClock.elapsedRealtimeNanos();
            if (i >= 0) {
                long cpuEnd = android.os.Process.getElapsedCpuTime();
                rows.append("sample ").append((t.checked()-t.start())/1000).append(' ')
                    .append((t.acquired()-t.checked())/1000).append(' ')
                    .append((t.scaled()-t.acquired())/1000).append(' ')
                    .append((t.readable()-t.scaled())/1000).append(' ')
                    .append((read-t.readable())/1000).append(' ')
                    .append((hud-read)/1000).append(' ')
                    .append((shore-hud)/1000).append(' ')
                    .append((end-shore)/1000).append(' ')
                    .append(cpuRead-cpuStart).append(' ').append(cpuEnd-cpuRead).append('\n');
            }
        }
        report(rows.toString());
        return frames + " frames";
    }

    /** Execute the native task until it stops. Each request selects only the required sensors. */
    private String drive(CastSession game, CoastalCore core, CoastalModels models, CoastMask mask,
            NativeRun.Patrol patrol) throws Exception {
        long start = game.now();
        try (var task = new NativeRun(patrol, start); var sheet = new CatchSheet()) {
            try {
                return execute(game, core, models, mask, task, sheet, start);
            } catch (TouchGame.LostFocus stopped) {
                task.interrupt();
                return task.result(patrol != null);
            }
        }
    }

    private String execute(CastSession game, CoastalCore core, CoastalModels models, CoastMask mask,
            NativeRun task, CatchSheet sheet, long start) throws Exception {
        NativeRun.Input previous = null;
        NativeRun.Request lastRequest = null;
        int lastFlags = -1;
        while (true) {
            var request = task.request();
            if (request == NativeRun.Request.DONE) return task.result(mask != null);
            if (request == NativeRun.Request.EVIDENCE) {
                String name = readResult(game, sheet);
                sheet.reset();
                report((game.now()-start) + "ms EVIDENCE " + name);
                task.dispatch(task.evidence(game.now(), name), game, core, null);
                continue;
            }
            long captureStart = game.now();
            boolean scan = request == NativeRun.Request.SCAN;
            Bitmap frame = game.frame();
            long captured = game.now();
            int flags;
            CoastalModels.Detection scene;
            byte[] map;
            try {
                if (request == NativeRun.Request.REEL) sheet.early(frame, game.now());
                flags = core.observe(frame);
                var observation = scan ? models.scan(core, mask) : null;
                map = scan ? observation.mask() : null;
                scene = scan ? observation.detection() : request == NativeRun.Request.AIM ? models.detect(core) : null;
            } finally {
                frame.recycle();
            }
            if (scene != null && !scene.fish().isEmpty()) flags |= CoastalCore.FISH;
            if (scene != null && CoastalCore.aligned(scene)) flags |= CoastalCore.HIT;
            var input = task.frame(game, flags, scan ? core.pixels() : null, map, scene);
            if (input != previous || request != lastRequest || flags != lastFlags || scene != null) {
                if (scan && "yes".equals(args.getString("timings"))) {
                    report("captureMs=" + (captured-captureStart) + " processMs=" + (game.now()-captured));
                }
                report((game.now()-start) + "ms " + request + " " + input + " flags=" + flags +
                        (scene == null ? "" : " " + scene.json()));
                previous = input;
                lastRequest = request;
                lastFlags = flags;
            }
            task.dispatch(input, game, core, scene);
        }
    }

    private String readResult(CastSession game, CatchSheet sheet) throws Exception {
        for (int i = 0; i < 10; i++) {
            game.delay(200);
            Bitmap frame = game.frame();
            try {
                game.requireGame();
                sheet.add(frame);
            } finally {
                frame.recycle();
            }
        }
        if ("yes".equals(args.getString("evidence"))) {
            sheet.save(new File(getTargetContext().getCacheDir(), "coastal.png"));
            report("cache/coastal.png");
        }
        try (CatchReader reader = new CatchReader(getTargetContext().getAssets())) {
            return sheet.read(reader);
        }
    }

    private String replayCatches() throws Exception {
        File dir = new File(getTargetContext().getFilesDir(), "coastal-frames");
        File[] files = dir.listFiles((d, name) -> name.endsWith(".png") && !name.endsWith(".frame.png"));
        if (files == null || files.length == 0) throw new IllegalArgumentException("Missing toast sheets");
        Arrays.sort(files);
        try (CatchReader reader = new CatchReader(getTargetContext().getAssets())) {
            for (File file : files) {
                Bitmap image = BitmapFactory.decodeFile(file.getAbsolutePath());
                if (image == null) throw new IllegalArgumentException(file.getName());
                try {
                    report(file.getName() + " catch=" + reader.read(image));
                } finally {
                    image.recycle();
                }
            }
        }
        return files.length + " sheets";
    }
}
