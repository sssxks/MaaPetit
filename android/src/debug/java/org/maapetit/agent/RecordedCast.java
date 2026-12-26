package org.maapetit.agent;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.view.MotionEvent;
import java.io.File;
import java.util.Arrays;
import java.util.function.Consumer;

/** Replays an app-private sequence without obtaining a UiAutomation handle. */
final class RecordedCast extends CastSession {
    private final File[] frames;
    private final Consumer<String> log;
    private int next;
    private long time;

    RecordedCast(File dir, Consumer<String> log) {
        this.log = log;
        frames = dir.listFiles((d, name) -> name.matches("[0-9]{8}\\.png"));
        if (frames == null || frames.length == 0) throw new IllegalArgumentException("No timestamped frames");
        Arrays.sort(frames);
    }

    @Override Bitmap capture() {
        while (next < frames.length) {
            File file = frames[next++];
            long stamp = Long.parseLong(file.getName().substring(0, 8));
            if (stamp < time) continue;
            time = stamp;
            Bitmap frame = BitmapFactory.decodeFile(file.getAbsolutePath());
            if (frame == null) throw new IllegalArgumentException(file.getName());
            return frame;
        }
        throw new IllegalStateException("Replay ended before the cast finished");
    }

    @Override long now() { return time; }
    @Override void delay(long millis) { time += millis; }
    @Override void requireGame() {}
    @Override void emit(long down, int action, int x, int y) {
        log.accept(time + "ms " + MotionEvent.actionToString(action) + " " + x + "," + y);
    }
}
