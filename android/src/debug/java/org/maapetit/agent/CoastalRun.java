package org.maapetit.agent;

import android.app.Activity;
import android.app.Instrumentation;
import android.app.UiAutomation;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.os.Bundle;
import android.os.SystemClock;
import android.util.Log;
import java.io.File;
import java.io.FileOutputStream;
import java.util.Arrays;
import org.json.JSONArray;
import org.json.JSONObject;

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
        try (CoastalCore core = new CoastalCore();
             CoastalModels models = new CoastalModels(getTargetContext().getAssets())) {
            String mode = args.getString("mode", "probe");
            String status = switch (mode) {
                case "probe", "cast" -> live(core, models, mode.equals("cast"));
                case "replay" -> replay(core, models);
                default -> throw new IllegalArgumentException("Expected probe, cast or replay");
            };
            result.putString("result", status);
        } catch (Exception | LinkageError e) {
            code = Activity.RESULT_CANCELED;
            result.putString("failure", Log.getStackTraceString(e));
        }
        finish(code, result);
    }

    private void report(String text) {
        Bundle progress = new Bundle();
        progress.putString("coastal", text);
        sendStatus(1, progress);
    }

    private String replay(CoastalCore core, CoastalModels models) throws Exception {
        File dir = new File(getTargetContext().getFilesDir(), "coastal-frames");
        File[] files = dir.listFiles((d, name) -> name.endsWith(".jpg"));
        if (files == null || files.length == 0) throw new IllegalArgumentException("Missing replay frames");
        Arrays.sort(files);
        for (File file : files) {
            Bitmap frame = BitmapFactory.decodeFile(file.getAbsolutePath());
            if (frame == null) throw new IllegalArgumentException(file.getName());
            try {
                int flags = core.observe(frame);
                String predictions = file.getName().startsWith("aim") ? models.detect(frame) : "";
                report(file.getName() + " hud=" + flags + " " + predictions);
            } finally {
                frame.recycle();
            }
        }
        return files.length + " frames";
    }

    private static void adjust(TouchGame game, JSONObject ring, JSONArray fish) throws Exception {
        if (ring == null || fish.length() == 0) return;
        double best = Double.POSITIVE_INFINITY, dx = 0, dy = 0;
        for (int i = 0; i < fish.length(); i++) {
            JSONObject target = fish.getJSONObject(i);
            double x = target.getDouble("cx") - ring.getDouble("cx");
            double y = target.getDouble("cy") - ring.getDouble("cy");
            double distance = x*x + y*y;
            if (distance < best) {
                best = distance;
                dx = x;
                dy = y;
            }
        }
        game.adjust(dx, dy);
    }

    private String live(CoastalCore core, CoastalModels models, boolean cast) throws Exception {
        UiAutomation ui = getUiAutomation(UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        try (TouchGame game = new TouchGame(ui)) {
            boolean aiming = true;
            CoastalCore.Action previous = null;
            long started = SystemClock.uptimeMillis();
            while (SystemClock.uptimeMillis() - started < 70000) {
                Bitmap frame = game.frame();
                int flags;
                JSONObject predictions;
                try {
                    flags = core.observe(frame);
                    predictions = aiming ? new JSONObject(models.detect(frame)) : null;
                } finally {
                    frame.recycle();
                }
                JSONArray fish = aiming ? predictions.getJSONArray("fish") : null;
                JSONObject ring = aiming ? predictions.optJSONObject("reticle") : null;
                if (aiming && fish.length() > 0) flags |= CoastalCore.FISH;
                if (ring != null && "hit".equals(ring.optString("state"))) flags |= CoastalCore.HIT;
                if (!cast) return "hud=" + flags + " " + predictions;
                long now = SystemClock.uptimeMillis();
                CoastalCore.Action action = core.step(now, flags, game.held(), now - game.changedAt());
                if (action != previous || aiming) {
                    report((now - started) + "ms " + action + " flags=" + flags
                            + (aiming ? " " + predictions : ""));
                    previous = action;
                }
                switch (action) {
                    case AIM -> { game.hold(); SystemClock.sleep(1150); }
                    case ADJUST -> { adjust(game, ring, fish); SystemClock.sleep(470); }
                    case RELEASE -> { game.release(); aiming = false; }
                    case WAIT -> SystemClock.sleep(15);
                    case HOLD -> game.hold();
                    case REST -> game.release();
                    default -> {
                        game.release();
                        if ("yes".equals(args.getString("evidence")) &&
                                (action == CoastalCore.Action.FINISHED || action == CoastalCore.Action.NO_REEL)) {
                            saveResults(game);
                        }
                        return action.name();
                    }
                }
            }
            return "SESSION_TIMEOUT";
        }
    }

    private void saveResults(TouchGame game) throws Exception {
        Bitmap sheet = Bitmap.createBitmap(240, 900, Bitmap.Config.ARGB_8888);
        try {
            android.graphics.Canvas canvas = new android.graphics.Canvas(sheet);
            for (int i = 0; i < 10; i++) {
                SystemClock.sleep(200);
                Bitmap frame = game.frame();
                try {
                    game.requireGame();
                    canvas.drawBitmap(frame, new android.graphics.Rect(0,285,240,375),
                            new android.graphics.Rect(0,90*i,240,90*(i+1)), null);
                } finally {
                    frame.recycle();
                }
            }
            File path = new File(getTargetContext().getCacheDir(), "coastal.png");
            try (FileOutputStream output = new FileOutputStream(path)) {
                if (!sheet.compress(Bitmap.CompressFormat.PNG, 100, output)) {
                    throw new java.io.IOException("Could not write result");
                }
            }
            report("cache/coastal.png");
        } finally {
            sheet.recycle();
        }
    }
}
