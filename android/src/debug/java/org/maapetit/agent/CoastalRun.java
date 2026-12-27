package org.maapetit.agent;

import android.app.Activity;
import android.app.Instrumentation;
import android.app.UiAutomation;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.os.Bundle;
import android.os.Debug;
import android.os.SystemClock;
import android.util.Base64;
import android.util.Log;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.util.Arrays;
import java.util.zip.DeflaterOutputStream;

/** Debug APK only. A single, explicitly requested field test. */
public final class CoastalRun extends Instrumentation {
    private Bundle args;
    private ScanOptions options;
    private ScanProfile stages;

    @Override public void onCreate(Bundle arguments) {
        args = arguments == null ? new Bundle() : arguments;
        start();
    }

    private CoastalModels openModels(String mode) throws Exception {
        options = ScanOptions.parse(mode, args);
        boolean route = "patrol".equals(mode) || "survey".equals(mode);
        boolean scanTest = "benchmark".equals(mode)
                || ("replay".equals(mode) && "yes".equals(args.getString("scan")));
        var search = switch (args.getString("search", route ? "auto" : "full")) {
            case "full" -> CoastalModels.Search.FULL;
            case "auto" -> CoastalModels.Search.AUTO;
            case "fast" -> {
                if (!scanTest) throw new IllegalArgumentException("Fast-only search requires benchmark or scan replay");
                yield CoastalModels.Search.FAST;
            }
            default -> throw new IllegalArgumentException("Expected auto, fast or full search");
        };
        if (!route && !scanTest && search != CoastalModels.Search.FULL)
            throw new IllegalArgumentException("Search requires a scan");
        return new CoastalModels(getTargetContext().getAssets(), options, profile("fish"), search);
    }

    @Override public void onStart() {
        Bundle result = new Bundle();
        int code = Activity.RESULT_OK;
        String mode = args.getString("mode", "probe");
        boolean field = mode.equals("probe") || mode.equals("cast") || mode.equals("patrol");
        CoastalCore core = new CoastalCore();
        boolean food = mode.equals("food-scan") || mode.equals("food-select") || mode.equals("food-rehearse");
        try (CoastalModels models = food ? null : openModels(mode)) {
            if ("stages".equals(args.getString("timings"))) {
                if (!mode.equals("patrol") && !mode.equals("survey") && !mode.equals("benchmark"))
                    throw new IllegalArgumentException("Stage timing requires patrol, survey or benchmark");
                stages = new ScanProfile();
            }
            if (models != null) report(models.configuration());
            String status = switch (mode) {
                case "probe", "cast", "patrol", "survey", "benchmark" -> live(core, models, mode, patrol(mode));
                case "food-scan", "food-select", "food-rehearse" -> live(core, null, mode, null);
                case "sequence" -> {
                    File dir = new File(getTargetContext().getFilesDir(), "coastal-sequence");
                    try (var recording = new RecordedCast(dir, this::report)) {
                        yield drive(recording, core, models, null, null);
                    }
                }
                case "replay" -> replay(core, models);
                case "catches" -> replayCatches();
                default -> throw new IllegalArgumentException("Expected benchmark, probe, cast, patrol, survey, replay, sequence or catches");
            };
            result.putString("result", status);
            if (field) remember(status);
        } catch (Exception | LinkageError e) {
            code = Activity.RESULT_CANCELED;
            if (food) {
                // An unexpected decoder exception may include private scan data.
                String message = e instanceof IllegalStateException ? e.getMessage() : "料理任务启动失败";
                result.putString("failure", message);
                new FoodStore(getTargetContext()).failure(message);
                finish(code, result);
                return;
            }
            result.putString("failure", Log.getStackTraceString(e));
            Log.e("MaaPetit", "Coastal test failed", e);
            if (field) remember(e instanceof IllegalStateException ? e.getMessage() : "启动失败，详见调试日志");
        }
        if (stages != null) {
            try {
                report(stages.save(getTargetContext().getCacheDir()));
            } catch (java.io.IOException | RuntimeException error) {
                Log.w("MaaPetit", "Could not save scan profile", error);
                report("scansUnavailable=true");
            }
        }
        finish(code, result);
    }

    private NativeRun.Route patrol(String mode) {
        if (args.containsKey("route")) {
            if (!"patrol".equals(mode) || !"island".equals(args.getString("route"))
                    || args.containsKey("casts") || args.containsKey("meals"))
                throw new IllegalArgumentException("Island patrol accepts only a measurement duration");
            return new NativeRun.Island(limit("seconds"));
        }
        if ("survey".equals(mode)) {
            if (args.containsKey("casts") || args.containsKey("meals") || !args.containsKey("seconds"))
                throw new IllegalArgumentException("Survey requires seconds and forbids casts and meals");
            return new NativeRun.Survey(limit("seconds"));
        }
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
                ? CoastMask.open(getTargetContext(), options, profile("shore")) : null) {
            String result;
            if (mask != null && "yes".equals(args.getString("masks"))) {
                var path = new File(getTargetContext().getCacheDir(), "coast-masks.bin");
                try (var output = new java.io.FileOutputStream(path)) {
                    result = replayFrames(core, models, mask, files, output);
                }
                report("masks=" + path);
            } else {
                result = replayFrames(core, models, mask, files, null);
            }
            report(models.configuration() + (mask == null ? "" : " " + mask.configuration()));
            if (profile("fish") != null) {
                report("fishProfile=" + models.finishProfile());
                if (mask != null) report("shoreProfile=" + mask.finishProfile());
            }
            return result;
        } finally {
            if (sample) Debug.stopMethodTracing();
        }
    }

    private String replayFrames(CoastalCore core, CoastalModels models, CoastMask mask, File[] files,
            java.io.OutputStream output) throws Exception {
        for (File file : files) {
            Bitmap frame = BitmapFactory.decodeFile(file.getAbsolutePath());
            if (frame == null) throw new IllegalArgumentException(file.getName());
            try {
                long start = SystemClock.elapsedRealtimeNanos();
                int flags = core.observe(frame);
                long hud = SystemClock.elapsedRealtimeNanos();
                var scan = mask != null ? models.scan(core, mask, true) : null;
                long coast = scan != null ? scan.segmentedAtNs() : hud;
                boolean detect = mask != null || "yes".equals(args.getString("all")) || file.getName().startsWith("aim");
                var scene = scan != null ? scan.detection() : detect ? models.detect(core) : null;
                long end = SystemClock.elapsedRealtimeNanos();
                if (output != null) output.write(scan.mask());
                String predictions = "";
                if (scene != null) {
                    var result = scene.json();
                    result.put("hudUs", (hud - start) / 1000);
                    if (scan != null) {
                        result.put("viewUs", (scan.viewAtNs() - hud) / 1000);
                        result.put("submitUs", (scan.submittedAtNs() - scan.viewAtNs()) / 1000);
                        var shore = scan.shore();
                        result.put("shoreStartUs", (shore.startedNs() - scan.viewAtNs()) / 1000);
                        result.put("shoreInputUs", (shore.preparedNs() - shore.startedNs()) / 1000);
                        result.put("shoreQueueUs", (shore.inferenceStartNs() - shore.preparedNs()) / 1000);
                        result.put("shoreInferUs", (shore.inferredNs() - shore.inferenceStartNs()) / 1000);
                        result.put("shoreMaskUs", (shore.completedNs() - shore.inferredNs()) / 1000);
                        result.put("shoreUs", (coast - hud) / 1000);
                        result.put("scanUs", (end - start) / 1000);
                        result.put("fast", scan.fast());
                    }
                    result.put("detectUs", (scan != null ? scan.detectNs() : end - coast) / 1000);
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
            NativeRun.Route patrol) throws Exception {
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
            configureCapture(game, mode);
            if (models == null) {
                FoodStore food = new FoodStore(getTargetContext());
                String rehearsal = "food-rehearse".equals(mode)
                        ? new String(Base64.decode(args.getString("plan", ""), Base64.DEFAULT),
                                java.nio.charset.StandardCharsets.UTF_8) : null;
                var request = food.request(mode, rehearsal)
                        .put("timings", "yes".equals(args.getString("timings")));
                try (ShopTrace trace = "yes".equals(args.getString("evidence"))
                        ? new ShopTrace(getTargetContext().getCacheDir()) : null) {
                    var inventory = new NativeFood(game, core, this::report, trace)
                            .run(getTargetContext().getAssets(), request);
                    return food.finish(mode, inventory);
                }
            }
            if ("benchmark".equals(mode)) {
                try (var mask = CoastMask.open(getTargetContext(), options, null)) {
                    report(mask.configuration());
                    return benchmark(game, core, models, mask);
                }
            }
            if ("probe".equals(mode)) {
                int flags = core.observe(game.frame());
                var scene = models.detect(core);
                report("hud=" + flags + " " + scene.json());
                return "鱼影 " + scene.fish().size() + " 条，鱼竿" +
                        ((flags & CoastalCore.READY) != 0 ? "已就绪" : "未就绪");
            }
            try (var mask = patrol != null ? CoastMask.open(getTargetContext(), options, null) : null) {
                if (mask != null) report(mask.configuration());
                return drive(game, core, models, mask, patrol);
            }
        }
    }

    private void configureCapture(TouchGame game, String mode) {
        String source = args.getString("capture", "benchmark".equals(mode) ? "ui" : "auto");
        if (args.containsKey("pixels") && !("benchmark".equals(mode) && "mirror".equals(source)))
            throw new IllegalArgumentException("Pixel comparison requires the mirror benchmark");
        boolean automatic = "auto".equals(source);
        if (!automatic && !"ui".equals(source) && !"mirror".equals(source))
            throw new IllegalArgumentException("Expected auto, ui or mirror capture");
        if (!"ui".equals(source)) {
            if (android.os.Build.VERSION.SDK_INT >= 29) {
                game.requireGame();
                try {
                    var pixels = switch (args.getString("pixels", "direct")) {
                        case "direct" -> MirrorCapture.Pixels.DIRECT;
                        case "bitmap" -> MirrorCapture.Pixels.BITMAP;
                        case "verify" -> MirrorCapture.Pixels.VERIFY;
                        default -> throw new IllegalArgumentException("Expected direct, bitmap or verify pixels");
                    };
                    game.mirror(getTargetContext(), pixels);
                } catch (MirrorCapture.Unavailable unsupported) {
                    if (!automatic) throw unsupported;
                    Log.w("MaaPetit", "Mirror unavailable, using UiAutomation", unsupported);
                }
            } else if (!automatic) {
                throw new IllegalStateException("镜像需要 Android 10 或更新版本");
            }
        }
        report("capture=" + (game.streaming() ? "mirror" : "ui"));
    }

    private String benchmark(TouchGame game, CoastalCore core, CoastalModels models, CoastMask mask)
            throws Exception {
        int frames = args.containsKey("frames") ? limit("frames") : 40;
        if (frames > 300) throw new IllegalArgumentException("Maximum 300 frames");
        boolean captureOnly = "yes".equals(args.getString("captureOnly"));
        boolean overlap = "yes".equals(args.getString("overlap"));
        if (captureOnly && overlap) throw new IllegalArgumentException("Overlap requires inference");
        report(ScanBenchmark.run(game, core, models, mask, frames, captureOnly, overlap, stages));
        return frames + " frames";
    }

    /** Execute the native task until it stops. Each request selects only the required sensors. */
    private String drive(CastSession game, CoastalCore core, CoastalModels models, CoastMask mask,
            NativeRun.Route patrol) throws Exception {
        long start = game.now();
        try (var task = new NativeRun(patrol, start); var sheet = new CatchSheet();
                var scans = patrol != null && game instanceof TouchGame live
                        ? new ScanFrames(live, core, !live.streaming() && !"no".equals(args.getString("overlap"))) : null) {
            var trace = scans != null && "yes".equals(args.getString("incidents"))
                    ? new PatrolTrace(getTargetContext().getCacheDir(),
                            patrol instanceof NativeRun.Survey survey ? survey.seconds() : 0) : null;
            try (trace; var recording = args.containsKey("recording")
                    ? new PatrolRecording(getTargetContext().getCacheDir(),
                            args.getString("recording", ""), start, patrol) : null) {
                execute(game, core, models, mask, scans, task, sheet, start, trace, recording);
                var summary = task.result();
                if (recording != null) recording.finish(game.now(), summary);
                String result = summary.display(patrol != null);
                if (trace != null) trace.finished(result);
                return result;
            } catch (TouchGame.LostFocus stopped) {
                task.interrupt();
                return task.result().display(patrol != null);
            } finally {
                if ("yes".equals(args.getString("contacts"))) {
                    report(task.searchReport());
                    report("runMs=" + (game.now() - start));
                }
                if (trace != null) report(trace.stats());
            }
        }
    }

    // Transport only. Rust selects and bounds the paired crops.
    private void reportPass(NativeRun task, int[] buffer) {
        long start = SystemClock.elapsedRealtimeNanos();
        int kind = task.searchSample(buffer);
        if (kind <= 0) return;
        var image = Bitmap.createBitmap(buffer, 5, 112, 112, 160, Bitmap.Config.ARGB_8888);
        try {
            var bytes = new ByteArrayOutputStream();
            if (!image.compress(Bitmap.CompressFormat.JPEG, 90, bytes) || bytes.size() > 20480) return;
            String data = Base64.encodeToString(bytes.toByteArray(), Base64.NO_WRAP);
            report("pass=" + kind + " from=" + buffer[0] + "," + buffer[1]
                    + " to=" + buffer[2] + "," + buffer[3] + " dt=" + buffer[4]
                    + " encodeUs=" + (SystemClock.elapsedRealtimeNanos()-start)/1000 + " " + data);
        } finally {
            image.recycle();
        }
    }

    private void execute(CastSession game, CoastalCore core, CoastalModels models, CoastMask mask,
            ScanFrames scans, NativeRun task, CatchSheet sheet, long start, PatrolTrace trace,
            PatrolRecording recording) throws Exception {
        NativeRun.Input previous = null;
        NativeRun.Request lastRequest = null;
        int lastFlags = -1;
        boolean timings = "yes".equals(args.getString("timings"));
        boolean contacts = "yes".equals(args.getString("contacts")) && game instanceof TouchGame;
        boolean measure = contacts || recording != null;
        boolean splash = contacts && "yes".equals(args.getString("splash"));
        boolean departures = contacts && "yes".equals(args.getString("departures"));
        int[] pass = contacts && trace != null && "yes".equals(args.getString("passes"))
                ? new int[5 + 112 * 160] : null;
        if (pass != null) task.searchSample(pass);
        boolean sampleSplash = false;
        boolean traceShore = "yes".equals(args.getString("traceShore"));
        boolean verbose = stages == null && recording == null && !"launcher".equals(args.getString("source"));
        long nextMask = 0;
        if (contacts) {
            task.searchReport();
            report("startUptimeMs=" + start);
        }
        long decidedAt = start;
        long releasedAt = 0, waitMs = 0;
        int samples = 0;
        while (true) {
            var request = task.request();
            if (measure && request != lastRequest) {
                // The touch adapter keeps requesting SCAN during approach.
                // Timestamp its transition to stationary aim before braking,
                // the final observation, the ready check and the first press.
                if (request == NativeRun.Request.AIM) {
                    if (contacts) report("intentMs=" + (decidedAt - start));
                    if (recording != null) recording.intent(decidedAt, false);
                }
                if (lastRequest == NativeRun.Request.AIM && previous != NativeRun.Input.RELEASE) {
                    if (contacts) report("cancelIntentMs=" + (decidedAt - start));
                    if (recording != null) recording.intent(decidedAt, true);
                }
            }
            if (lastRequest == NativeRun.Request.BITE && request != lastRequest) {
                if (contacts) report(task.contact(waitMs, request == NativeRun.Request.REEL));
                if (recording != null) recording.contact(decidedAt, task.firstDipMs(), waitMs,
                        request == NativeRun.Request.REEL);
                if (trace != null) trace.afterBite(request, contacts && task.missingDip());
            }
            if (request == NativeRun.Request.DONE) return;
            if (request == NativeRun.Request.EVIDENCE) {
                String name = readResult(game, sheet, ++samples, timings);
                if (trace != null) trace.landing(samples, name, sheet);
                sheet.reset();
                if (recording != null) recording.landed(game.now(), name);
                report((game.now()-start) + "ms EVIDENCE " + name);
                task.dispatch(task.evidence(game.now(), name), game, null);
                continue;
            }
            boolean moving = previous != null && previous.moving();
            ScanFrames.Frame scan = request == NativeRun.Request.SCAN ? scans.next(moving) : null;
            int flags;
            CoastalModels.Detection scene;
            byte[] map = null;
            CoastalModels.Scan observation = null;
            TouchGame.Capture aimCapture = null;
            long begin = SystemClock.elapsedRealtimeNanos();
            long hudDone = 0;
            long joined = 0;
            if (scan != null) {
                flags = scan.core().gearHud(true);
                if (stages != null) hudDone = SystemClock.elapsedRealtimeNanos();
                // Landing dialogue and gear cues need no scene inference.
                if ((flags & CoastalCore.READY) != 0) {
                    observation = models.scan(scan.core(), mask, moving && !task.tracking());
                    map = observation.mask();
                    scene = observation.detection();
                } else {
                    scene = null;
                }
                if (stages != null) joined = SystemClock.elapsedRealtimeNanos();
            } else {
                if (request == NativeRun.Request.REEL) {
                    Bitmap frame = game.frame();
                    sheet.early(frame, game.now());
                    core.read(frame);
                } else {
                    game.read(core);
                }
                if (measure && request == NativeRun.Request.BITE && game instanceof TouchGame live) {
                    long ageMs = Math.max(0, (SystemClock.elapsedRealtimeNanos()
                            - live.timing().delivered()) / 1_000_000);
                    waitMs = Math.max(0, game.now() - releasedAt - ageMs);
                    flags = task.biteHud(core.pixels(), waitMs, trace);
                    if (sampleSplash && waitMs >= 700) {
                        // A single diagnostic inference on the delivered frame. Never feed
                        // the result back to the task or delay a visible hook prompt.
                        sampleSplash = false;
                        if (waitMs <= 950 && (flags & CoastalCore.BITE) == 0) {
                            long started = SystemClock.elapsedRealtimeNanos();
                            var water = models.splash(core);
                            long cost = (SystemClock.elapsedRealtimeNanos() - started) / 1000;
                            report("splashMs=" + waitMs + " detectUs=" + cost
                                    + " heading=" + water.heading() + " " + water.json());
                        }
                    }
                    if (departures && task.shadowProbe() > 0) {
                        long started = SystemClock.elapsedRealtimeNanos();
                        var water = models.detect(core, false);
                        long cost = (SystemClock.elapsedRealtimeNanos() - started) / 1000;
                        report("probeMs=" + waitMs + " sequence=" + task.shadowProbe()
                                + " detectUs=" + cost + " " + water.json());
                    }
                } else {
                    flags = request == NativeRun.Request.AIM && !game.held() && game instanceof TouchGame
                            ? core.gearHud(false) : core.hud();
                }
                if (timings) hudDone = SystemClock.elapsedRealtimeNanos();
                if (recording != null && request == NativeRun.Request.AIM && game instanceof TouchGame live)
                    aimCapture = live.timing();
                // Only a held rod can have a reticle. Keep both fresh fish and
                // gear checks before injecting the initial press.
                scene = request == NativeRun.Request.AIM && (game.held() || (flags & CoastalCore.READY) != 0)
                        ? models.detect(core, game.held()) : null;
                // Revalidate after inference while the task is still idle. A
                // transient overlay must not commit a press or abort the run.
                if (scene != null && !scene.fish().isEmpty() && !game.held() && game instanceof TouchGame live)
                    flags = live.freshGear(core);
            }
            if (scene != null && !scene.fish().isEmpty()) flags |= CoastalCore.FISH;
            if (scene != null && CoastalCore.aligned(scene)) flags |= CoastalCore.HIT;
            if (scene != null && scene.reticle() != null) flags |= CoastalCore.RETICLE;
            boolean aiming = request == NativeRun.Request.AIM && game.held() && scans != null;
            if (aiming) flags |= scene.heading();
            long age = aiming && game instanceof TouchGame live ? Math.max(0,
                    (SystemClock.elapsedRealtimeNanos() - live.timing().delivered()) / 1_000_000) : 0;
            var input = aiming ? task.aim(game, age, flags, scene)
                    : task.frame(game, flags, map == null ? null : scan.core().pixels(), map, scene);
            long decision = recording != null || (scan != null && stages != null)
                    ? SystemClock.elapsedRealtimeNanos() : 0;
            if (measure) decidedAt = game.now();
            String motion = timings || trace != null ? task.motion(input) : "";
            if (scan != null) {
                long end = SystemClock.elapsedRealtimeNanos();
                if (!input.moving()) scans.stopMoving();
                if (traceShore && map != null && (game.now() >= nextMask || !input.moving())) {
                    nextMask = game.now() + 250;
                    var bytes = new ByteArrayOutputStream();
                    try (var zip = new DeflaterOutputStream(bytes)) {
                        zip.write(map);
                    }
                    report("shoreMs=" + (game.now()-start) + " " + Base64.encodeToString(bytes.toByteArray(), Base64.NO_WRAP));
                }
                if (timings) {
                    var t = scan.timing();
                    // Fish detection and segmentation overlap. Attribute all frames
                    // to their actual completion times relative to the same start.
                    String stages = "";
                    if (observation != null) {
                        long submitted = observation.submittedAtNs();
                        long fish = submitted + observation.detectNs();
                        long shore = observation.segmentedAtNs();
                        stages = " submitUs=" + (submitted - begin) / 1000
                                + " fishEndUs=" + (fish - begin) / 1000
                                + " shoreEndUs=" + (shore - begin) / 1000
                                + " afterUs=" + (end - Math.max(fish, shore)) / 1000;
                    }
                    report("captureMs=" + (scan.read()-t.start())/1_000_000 +
                            " processMs=" + (end-begin)/1_000_000 +
                            " resultMs=" + (end-t.start())/1_000_000 +
                            " deliveredMs=" + (end-t.delivered())/1_000_000 +
                            " queuedMs=" + (begin-scan.read())/1_000_000 +
                            " prefetched=" + scan.prefetched() + " fast=" + (observation != null && observation.fast()) +
                            " tracking=" + task.tracking() + motion + stages + (map == null ? " hudOnly=true" : ""));
                }
            }
            long now = game.now();
            long held = game.held() ? now - game.changedAt() : 0;
            if (timings && request == NativeRun.Request.AIM) {
                report("aimUs=" + (SystemClock.elapsedRealtimeNanos() - begin) / 1000
                        + " heldMs=" + held + models.aimTimings() + " ageMs=" + age + motion
                        + " captureHudUs=" + (hudDone - begin) / 1000
                        + " headingUs=" + models.headingUs());
            }
            // The launcher discards the shell stream. Don't serialize every
            // scene or send 30 Binder reports per second to a closed consumer.
            boolean changed = input != previous || request != lastRequest || flags != lastFlags;
            boolean log = verbose && (changed || scene != null);
            if (trace != null || log) {
                String detections = scene == null ? "" : " " + scene.json();
                if (trace != null) trace.sample(now - start, request, input, flags, motion,
                        (scan == null ? core : scan.core()).pixels(), map, detections, held, age,
                        aiming ? models.proposals() : 0);
                if (log) report((now - start) + "ms " + request + " " + input + " flags=" + flags + detections);
            }
            if (recording != null && request != NativeRun.Request.REEL) {
                switch (request) {
                    case SCAN -> recording.scan(decidedAt, task, input, scene, scan.timing(), begin, decision,
                            observation != null && observation.fast());
                    case AIM -> recording.aim(decidedAt, task, input, scene, aimCapture, decision, models.fishUs());
                    case BITE -> { if (changed) recording.bite(decidedAt, input, task.action()); }
                    default -> throw new IllegalStateException("Unexpected recorded frame");
                }
            }
            previous = input;
            lastRequest = request;
            lastFlags = flags;
            android.os.Trace.beginSection("MaaPetit.dispatch");
            try {
                long previousTouch = game.changedAt();
                boolean wasHeld = game.held();
                long commandAt = recording == null ? 0 : game.now();
                long dispatch = decision != 0 ? SystemClock.elapsedRealtimeNanos() : 0;
                task.dispatch(input, game, scene);
                if (recording != null && request == NativeRun.Request.REEL && (changed || wasHeld != game.held()))
                    recording.reel(decidedAt, input, flags, wasHeld != game.held() ? game.changedAt() : -1);
                if (recording != null && request == NativeRun.Request.AIM && game.changedAt() != previousTouch)
                    recording.touch(commandAt, game.changedAt(), input);
                if (scan != null && stages != null) {
                    stages.record(scan, observation, input, task.tracking(), begin, hudDone, joined, decision,
                            dispatch, SystemClock.elapsedRealtimeNanos());
                }
                if (request == NativeRun.Request.AIM && input == NativeRun.Input.RELEASE) {
                    releasedAt = game.changedAt();
                    sampleSplash = splash;
                    if (trace != null) trace.released(task, core.pixels());
                    if (contacts) {
                        report(task.searchReport());
                        if (pass != null) reportPass(task, pass);
                        report("releaseMs=" + (releasedAt - start) + " aimMs=" + (releasedAt - game.downAt())
                                + " flags=" + flags + " " + scene.json());
                    }
                }
                if (timings && request == NativeRun.Request.AIM && input != NativeRun.Input.DELAY)
                    report("touch=" + input + " completedMs=" + (game.changedAt() - start)
                            + " commandMs=" + (now - start));
            } finally {
                android.os.Trace.endSection();
            }
        }
    }

    private String readResult(CastSession game, CatchSheet sheet, int sample, boolean timings) throws Exception {
        long start = SystemClock.elapsedRealtimeNanos();
        String evidence = args.getString("evidence", "no");
        // Explicit recording and scripted replays require the full ten frames.
        boolean save = "yes".equals(evidence) || ("series".equals(evidence) && sample <= 12);
        boolean live = game instanceof TouchGame && !save;
        long readerNs = 0, ocrNs = 0;
        int rows = 0;
        String name = null;
        while (rows < 10 && name == null) {
            game.delay(200);
            Bitmap frame = game.frame();
            game.requireGame();
            sheet.add(frame);
            rows++;
            if (!live && rows < 10) continue;
            long before = SystemClock.elapsedRealtimeNanos();
            var result = sheet.read(getTargetContext().getAssets(), rows == 10);
            readerNs += result.readyNs() - before;
            ocrNs += SystemClock.elapsedRealtimeNanos() - result.readyNs();
            name = result.name();
        }
        long sampled = SystemClock.elapsedRealtimeNanos();
        if (save) {
            String file = "series".equals(evidence) ? "coastal-" + sample + ".png" : "coastal.png";
            sheet.save(new File(getTargetContext().getCacheDir(), file));
            report("cache/" + file);
        }
        if (timings || "yes".equals(args.getString("contacts"))) {
            long end = SystemClock.elapsedRealtimeNanos();
            report("sampleUs=" + (sampled - start - readerNs - ocrNs) / 1000 + " saveUs=" + (end - sampled) / 1000
                    + " readerUs=" + readerNs / 1000 + " ocrUs=" + ocrNs / 1000 + " rows=" + rows);
        }
        return name;
    }

    private String replayCatches() throws Exception {
        File dir = new File(getTargetContext().getFilesDir(), "coastal-frames");
        File[] files = dir.listFiles((d, name) -> name.endsWith(".png") && !name.endsWith(".frame.png"));
        if (files == null || files.length == 0) throw new IllegalArgumentException("Missing toast sheets");
        Arrays.sort(files);
        boolean timings = "yes".equals(args.getString("timings"));
        String profile = BuildConfig.PETIT_REC && "yes".equals(args.getString("operators"))
                ? new File(getTargetContext().getCacheDir(), "rec").getAbsolutePath() : null;
        try (var reader = new CatchReader(getTargetContext().getAssets(), profile)) {
            for (File file : files) {
                Bitmap image = BitmapFactory.decodeFile(file.getAbsolutePath());
                if (image == null) throw new IllegalArgumentException(file.getName());
                try {
                    long start = SystemClock.elapsedRealtimeNanos();
                    String name = reader.read(image);
                    long elapsed = SystemClock.elapsedRealtimeNanos() - start;
                    report(file.getName() + " catch=" + name);
                    if (timings) report("ocrUs=" + elapsed / 1000);
                } finally {
                    image.recycle();
                }
            }
            if (profile != null) report("profile=" + reader.finishProfile());
        }
        return files.length + " sheets";
    }
}
