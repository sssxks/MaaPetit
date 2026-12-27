package org.maapetit.agent;

import android.os.SystemClock;
import android.util.AtomicFile;
import android.util.JsonWriter;
import java.io.BufferedWriter;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStreamWriter;
import java.nio.charset.StandardCharsets;

/** Opt-in, bounded recording of observations and decisions. No logging or
 * screenshots on the transport path. Publish once the task has a result. */
final class PatrolRecording implements AutoCloseable {
    private final AtomicFile file;
    private FileOutputStream stream;
    private final JsonWriter out;
    private final long start;
    private int count;

    PatrolRecording(File cache, String id, long start, NativeRun.Route route) throws IOException {
        if (!(route instanceof NativeRun.Island run) || run.seconds() < 1 || run.seconds() > 720
                || !id.matches("[1-9][0-9]{0,17}"))
            throw new IllegalArgumentException("Recordings need a numeric id and a timed island patrol");
        this.start = start;
        long epoch = System.currentTimeMillis() - (SystemClock.uptimeMillis() - start);
        file = new AtomicFile(new File(cache, "coastal-recording.json"));
        stream = file.startWrite();
        try {
            out = new JsonWriter(new BufferedWriter(
                    new OutputStreamWriter(stream, StandardCharsets.UTF_8), 32 * 1024));
            out.beginObject().name("version").value(1).name("id").value(Long.parseLong(id))
                    .name("epoch_us").value(epoch * 1000).name("uptime_ms").value(start)
                    .name("seconds").value(run.seconds()).name("events").beginArray();
        } catch (IOException | RuntimeException error) {
            close();
            throw error;
        }
    }

    private JsonWriter event(long at, String kind) throws IOException {
        // Fewer than 50k frames at 60 fps. Also bound unusually dense scenes.
        if (++count > 60000 || (count % 128 == 0 && stream.getChannel().position() > 24L * 1024 * 1024))
            throw new IOException("Coastal recording limit exceeded");
        return out.beginObject().name("ms").value(at - start).name("kind").value(kind);
    }

    void intent(long at, boolean cancelled) throws IOException {
        event(at, cancelled ? "cancel" : "intent").endObject();
    }

    void contact(long at, int firstDip, long wait, boolean hooked) throws IOException {
        event(at, "contact").name("first_dip_ms").value(firstDip)
                .name("wait_ms").value(wait).name("hooked").value(hooked).endObject();
    }

    void landed(long at, String name) throws IOException {
        event(at, "catch").name("name").value(name).endObject();
    }

    void touch(long command, long at, NativeRun.Input input) throws IOException {
        event(at, "touch").name("input").value(input.name())
                .name("cost_ms").value(at - command).endObject();
    }

    void scan(long at, NativeRun task, NativeRun.Input input, CoastalModels.Detection scene,
            TouchGame.Capture capture, long begin, long decision, boolean fast) throws IOException {
        // Use the same microsecond endpoints as ScanProfile's stage trace.
        long endUs = decision / 1000;
        event(at, "scan").name("input").value(input.name()).name("action").value(task.action().name())
                .name("tracking").value(task.tracking()).name("lost_shadow").value(task.lostShadow())
                .name("hud_only").value(scene == null).name("fast").value(fast)
                .name("process_us").value(endUs - begin / 1000)
                .name("request_us").value(endUs - capture.start() / 1000)
                .name("delivered_us").value(endUs - capture.delivered() / 1000);
        frame(at, decision, capture, scene);
    }

    void aim(long at, NativeRun task, NativeRun.Input input, CoastalModels.Detection scene,
            TouchGame.Capture capture, long decision, long detectUs) throws IOException {
        event(at, "aim").name("input").value(input.name()).name("action").value(task.action().name());
        if (scene != null) out.name("detection_us").value(detectUs);
        frame(at, decision, capture, scene);
    }

    private void frame(long at, long decision, TouchGame.Capture capture,
            CoastalModels.Detection scene) throws IOException {
        // Mirror delivery uses elapsedRealtime, while task times use uptime.
        // Transfer the measured age, not an offset measured on the host.
        long age = (decision - capture.delivered()) / 1_000_000;
        out.name("frame").beginObject().name("ms").value(Math.max(0, at - start - age))
                .name("fish").beginArray();
        if (scene != null) {
            for (var fish : scene.fish()) {
                out.beginObject().name("box").beginArray()
                        .value((int)Math.rint(fish.x())).value((int)Math.rint(fish.y()))
                        .value(Math.max(1, (int)Math.rint(fish.w())))
                        .value(Math.max(1, (int)Math.rint(fish.h()))).endArray()
                        .name("score").value(fish.score()).name("gold").value(fish.gold()).endObject();
            }
        }
        out.endArray();
        if (scene != null && scene.reticle() != null) {
            out.name("reticle").beginArray().value(scene.reticle().cx()).value(scene.reticle().cy()).endArray();
            out.name("reticle_state").value(scene.reticle().state().name());
        }
        out.endObject().endObject();
    }

    void bite(long at, NativeRun.Input input, NativeRun.Action action) throws IOException {
        event(at, "bite").name("hook").value(input == NativeRun.Input.HOLD)
                .name("retract").value(action == NativeRun.Action.RETRACT).endObject();
    }

    void reel(long at, NativeRun.Input input, int flags, long appliedAt) throws IOException {
        event(at, "reel").name("input").value(input.name())
                .name("red").value((flags & CoastalCore.RED) != 0)
                .name("wheel").value((flags & CoastalCore.REEL) != 0);
        // REST is also returned during cooldown. Count a lift only when
        // dispatch actually changed the touch state.
        if (appliedAt >= 0) out.name("touch_ms").value(appliedAt - start);
        out.endObject();
    }

    void finish(long at, NativeRun.Result result) throws IOException {
        out.endArray().name("elapsed_ms").value(at - start).name("summary").beginObject()
                .name("reason").value(result.reason())
                .name("attempts").value(result.attempts())
                .name("bites").value(result.bites())
                .name("meals").value(result.meals())
                .name("catches").value(result.catches().size()).endObject().endObject();
        out.flush();
        file.finishWrite(stream);
        stream = null;
    }

    @Override public void close() {
        if (stream != null) file.failWrite(stream);
        stream = null;
    }
}
