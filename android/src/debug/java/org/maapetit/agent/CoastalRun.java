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
        try (CoastalCore core = new CoastalCore();
             CoastalModels models = new CoastalModels(getTargetContext().getAssets(), threads())) {
            String status = switch (mode) {
                case "probe", "cast", "patrol" -> live(core, models, mode);
                case "sequence" -> {
                    File dir = new File(getTargetContext().getFilesDir(), "coastal-sequence");
                    try (var recording = new RecordedCast(dir, this::report)) {
                        yield run(recording, core, models, true).status();
                    }
                }
                case "replay" -> replay(core, models);
                case "catches" -> replayCatches();
                default -> throw new IllegalArgumentException("Expected probe, cast, patrol, replay, sequence or catches");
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

    private int threads() {
        if (!"replay".equals(args.getString("mode"))) return 0;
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
        try {
            return replayFrames(core, models, files);
        } finally {
            if (sample) Debug.stopMethodTracing();
        }
    }

    private String replayFrames(CoastalCore core, CoastalModels models, File[] files) throws Exception {
        for (File file : files) {
            Bitmap frame = BitmapFactory.decodeFile(file.getAbsolutePath());
            if (frame == null) throw new IllegalArgumentException(file.getName());
            try {
                long start = SystemClock.elapsedRealtimeNanos();
                int flags = core.observe(frame);
                long hud = SystemClock.elapsedRealtimeNanos();
                boolean detect = "yes".equals(args.getString("all")) || file.getName().startsWith("aim");
                var scene = detect ? models.detect(core) : null;
                long end = SystemClock.elapsedRealtimeNanos();
                String predictions = "";
                if (scene != null) {
                    var result = scene.json();
                    result.put("hudUs", (hud - start) / 1000);
                    result.put("detectUs", (end - hud) / 1000);
                    if (scene.reticle() != null && scene.reticle().state() == CoastalModels.State.MISS) {
                        int[] drag = CoastalCore.drag(CastSession.ROD_X, CastSession.ROD_Y, scene);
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

    private String live(CoastalCore core, CoastalModels models, String mode) throws Exception {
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
            if ("patrol".equals(mode)) {
                try (var mask = new CoastMask(getTargetContext()); var planner = new PatrolCore()) {
                    var coast = new TouchCoast(game, core, models, mask, () -> {
                        try (var rod = new CoastalCore()) {
                            return run(game, rod, models, true);
                        }
                    });
                    return PatrolLoop.run(coast, planner, this::report);
                }
            }
            return run(game, core, models, "cast".equals(mode)).status();
        }
    }

    private PatrolLoop.Result run(CastSession game, CoastalCore core, CoastalModels models, boolean cast)
            throws Exception {
        try (CatchSheet sheet = new CatchSheet()) {
            boolean aiming = true;
            CoastalCore.Action previous = null;
            long started = game.now();
            while (game.now() - started < 70000) {
                Bitmap frame = game.frame();
                int flags;
                CoastalModels.Detection predictions;
                try {
                    if (previous == CoastalCore.Action.HOLD || previous == CoastalCore.Action.REST) {
                        sheet.early(frame, game.now());
                    }
                    flags = core.observe(frame);
                    predictions = aiming ? models.detect(core) : null;
                } finally {
                    frame.recycle();
                }
                if (aiming && !predictions.fish().isEmpty()) flags |= CoastalCore.FISH;
                if (aiming && predictions.reticle() != null &&
                        predictions.reticle().state() == CoastalModels.State.HIT) flags |= CoastalCore.HIT;
                if (!cast) {
                    report("hud=" + flags + " " + predictions.json());
                    return new PatrolLoop.Result("鱼影 " + predictions.fish().size() + " 条，鱼竿" +
                            ((flags & CoastalCore.READY) != 0 ? "已就绪" : "未就绪"), null, false);
                }
                long now = game.now();
                CoastalCore.Action action = core.step(now, flags, game.held(), now - game.changedAt());
                if (action != previous || aiming) {
                    report((now - started) + "ms " + action + " flags=" + flags
                            + (aiming ? " " + predictions.json() : ""));
                    previous = action;
                }
                switch (action) {
                    case AIM -> {
                        game.beforeCast(core);
                        game.hold();
                        game.delay(1150);
                    }
                    case ADJUST -> { game.adjust(predictions); game.delay(470); }
                    case RELEASE -> { game.release(); aiming = false; }
                    case WAIT -> game.delay(15);
                    case HOLD -> game.hold();
                    case REST -> game.release();
                    default -> {
                        game.release();
                        if (action == CoastalCore.Action.FINISHED || action == CoastalCore.Action.NO_REEL) {
                            String name = readResult(game, sheet);
                            if (name != null) return new PatrolLoop.Result("钓到" + name, name, true);
                        }
                        String status = switch (action) {
                            case NOT_READY -> "鱼竿未就绪";
                            case NO_FISH -> "未发现鱼影";
                            case CANCELLED -> "鱼竿已收回，未等到咬钩";
                            case NO_BITE -> "未等到咬钩，请检查鱼竿";
                            case NO_REEL, FINISHED -> "已提竿，渔获待确认";
                            default -> "收线超时，请检查鱼竿";
                        };
                        return new PatrolLoop.Result(status, null, switch (action) {
                            case NO_FISH, NO_REEL, FINISHED -> true;
                            default -> false;
                        });
                    }
                }
            }
            return new PatrolLoop.Result("本次运行超时", null, false);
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
