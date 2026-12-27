package org.maapetit.agent;

import android.content.AttributionSource;
import android.content.Context;
import android.content.ContextWrapper;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioTimestamp;
import android.media.MediaRecorder;
import android.os.Looper;
import android.os.Process;
import android.os.SystemClock;
import android.util.JsonWriter;
import androidx.annotation.RequiresApi;
import java.io.BufferedOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStreamWriter;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;

/** Debug shell entry point. Uses the shell's audio routing permission,
 * never a microphone or a device-wide audio source. */
@RequiresApi(31)
public final class GameAudio {
    private static final String GAME = "com.HoYoverse.Planet";
    private static final String SHELL = "com.android.shell";
    private static final int RATE = 48000;
    private static final int SOURCE = MediaRecorder.AudioSource.REMOTE_SUBMIX;

    // One sequential stream per shell invocation. Returns a sample position
    // in this recording, independent of host scheduling and ADB latency.
    private static native long analyze(byte[] pcm, int bytes);

    public static void main(String[] args) {
        try {
            if (Process.myUid() != Process.SHELL_UID || android.os.Build.VERSION.SDK_INT < 31)
                throw new IllegalStateException("Requires Android 12+ and ADB shell");
            Context context = context();
            var app = context.getPackageManager().getApplicationInfo(BuildConfig.APPLICATION_ID, 0);
            var extracted = new File(app.nativeLibraryDir, "libpetit_agent.so");
            System.load(extracted.isFile() ? extracted.getAbsolutePath()
                    : app.sourceDir + "!/lib/arm64-v8a/libpetit_agent.so");
            if (args.length == 1 && args[0].equals("check-v1")) {
                // Verify the bridge without registering a route or reading audio.
                gameUid(context);
                if (analyze(new byte[3840], 3840) != -1) throw new IllegalStateException("Audio probe failed");
            } else {
                if (args.length != 3 || !args[0].matches("[1-9][0-9]{0,17}"))
                    throw new IllegalArgumentException("Expected recording id, seconds and output mode");
                int seconds = Integer.parseInt(args[1]);
                if (seconds < 1 || seconds > 820) throw new IllegalArgumentException("Invalid duration");
                boolean monitor = switch (args[2]) {
                    case "quiet" -> false;
                    case "monitor" -> true;
                    default -> throw new IllegalArgumentException("Expected quiet or monitor");
                };
                capture(context, Long.parseLong(args[0]), seconds, monitor);
            }
        } catch (Exception | LinkageError failure) {
            failure.printStackTrace(System.err);
            System.exit(1);
        }
        System.exit(0);
    }

    @SuppressWarnings("deprecation")
    private static Context context() throws Exception {
        Looper.prepareMainLooper();
        Class<?> thread = Class.forName("android.app.ActivityThread");
        Object runtime = thread.getMethod("systemMain").invoke(null);
        Context system = (Context)thread.getMethod("getSystemContext").invoke(runtime);
        return new ContextWrapper(system.createPackageContext(SHELL, 0)) {
            @Override public String getOpPackageName() { return SHELL; }
            @Override public AttributionSource getAttributionSource() {
                return new AttributionSource.Builder(Process.myUid()).setPackageName(SHELL)
                        .setPid(Process.myPid()).build();
            }
        };
    }

    private static int gameUid(Context context) throws Exception {
        var packages = context.getPackageManager();
        int uid = packages.getApplicationInfo(GAME, 0).uid;
        String[] owners = packages.getPackagesForUid(uid);
        if (owners == null || owners.length != 1 || !GAME.equals(owners[0]))
            throw new IllegalStateException("Game must have its own UID");
        return uid;
    }

    private static AudioFormat stereo(int mask) {
        return new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(RATE).setChannelMask(mask).build();
    }

    private static Object build(Object builder) throws ReflectiveOperationException {
        return builder.getClass().getMethod("build").invoke(builder);
    }

    // AudioPolicy is a platform API. If the UID rule or the registered
    // address is unavailable, fail before starting the game task.
    private static void capture(Context context, long id, int seconds, boolean monitor) throws Exception {
        String ns = "android.media.audiopolicy.";
        Class<?> rule = Class.forName(ns + "AudioMixingRule");
        Class<?> mix = Class.forName(ns + "AudioMix");
        Class<?> policy = Class.forName(ns + "AudioPolicy");
        Object rules = Class.forName(ns + "AudioMixingRule$Builder").getConstructor().newInstance();
        rules.getClass().getMethod("addMixRule", int.class, Object.class)
                .invoke(rules, rule.getField("RULE_MATCH_UID").getInt(null), gameUid(context));
        Object builder = Class.forName(ns + "AudioMix$Builder").getConstructor(rule).newInstance(build(rules));
        int flags = mix.getField("ROUTE_FLAG_LOOP_BACK").getInt(null);
        if (monitor) flags |= mix.getField("ROUTE_FLAG_RENDER").getInt(null);
        builder.getClass().getMethod("setRouteFlags", int.class).invoke(builder, flags);
        builder.getClass().getMethod("setFormat", AudioFormat.class)
                .invoke(builder, stereo(AudioFormat.CHANNEL_OUT_STEREO));
        Object route = build(builder);
        Object config = Class.forName(ns + "AudioPolicy$Builder").getConstructor(Context.class).newInstance(context);
        config.getClass().getMethod("addMix", mix).invoke(config, route);
        Object registration = build(config);
        AudioManager audio = context.getSystemService(AudioManager.class);
        var unregister = AudioManager.class.getMethod("unregisterAudioPolicy", policy);
        if ((int)AudioManager.class.getMethod("registerAudioPolicy", policy).invoke(audio, registration) != 0)
            throw new IllegalStateException("Game audio routing unavailable");
        try {
            String address = (String)mix.getMethod("getRegistration").invoke(route);
            if (address == null || address.isEmpty()) throw new IllegalStateException("Unregistered audio mix");
            AudioRecord record = sink(context, address);
            try {
                if (record.getAudioSource() != SOURCE || record.getChannelCount() != 2
                        || record.getSampleRate() != RATE)
                    throw new IllegalStateException("Unexpected game audio format");
                write(record, id, seconds);
            } finally {
                record.release();
            }
        } finally {
            unregister.invoke(audio, registration);
        }
    }

    private static AudioRecord sink(Context context, String address) throws Exception {
        var attrs = new AudioAttributes.Builder();
        attrs.getClass().getMethod("setInternalCapturePreset", int.class).invoke(attrs, SOURCE);
        var tag = attrs.getClass().getMethod("addTag", String.class);
        tag.invoke(attrs, "addr=" + address);
        tag.invoke(attrs, "fixedVolume");
        var builder = new AudioRecord.Builder().setContext(context)
                .setAudioFormat(stereo(AudioFormat.CHANNEL_IN_STEREO)).setBufferSizeInBytes(38400);
        builder.getClass().getMethod("setAudioAttributes", AudioAttributes.class).invoke(builder, attrs.build());
        return builder.build();
    }

    private static void write(AudioRecord record, long id, int seconds) throws IOException {
        byte[] block = new byte[3840]; // 20 ms of stereo s16le
        var timestamp = new AudioTimestamp();
        long[] starts = new long[seconds + 1];
        long[] knocks = new long[seconds * 17 + 1];
        int hits = 0;
        long analysisNs = 0;
        int samples = 0;
        int frames = 0;
        File stop = new File("stop-audio");
        long epoch = System.currentTimeMillis() - SystemClock.uptimeMillis();
        long deadline = SystemClock.elapsedRealtime() + (seconds + 2) * 1000L;
        try (var raw = new BufferedOutputStream(new FileOutputStream("ambient.pcm"), 65536)) {
            record.startRecording();
            while (frames < seconds * RATE && SystemClock.elapsedRealtime() < deadline) {
                int n = record.read(block, 0, block.length, AudioRecord.READ_BLOCKING);
                if (n <= 0 || n % 4 != 0) throw new IOException("Incomplete audio block");
                raw.write(block, 0, n);
                frames += n / 4;
                long before = SystemClock.elapsedRealtimeNanos();
                long candidate = analyze(block, n);
                analysisNs += SystemClock.elapsedRealtimeNanos() - before;
                if (candidate < -1) throw new IOException("Invalid playback audio");
                if (candidate >= 0) knocks[hits++] = candidate;
                if (frames % RATE < n / 4
                        && record.getTimestamp(timestamp, AudioTimestamp.TIMEBASE_MONOTONIC) == AudioRecord.SUCCESS) {
                    starts[samples++] = timestamp.nanoTime - timestamp.framePosition * 1_000_000_000L / RATE;
                }
                if (frames % (RATE / 5) < n / 4 && stop.exists()) break;
            }
            record.stop();
        }
        if (samples == 0) throw new IOException("No audio timestamps");
        Arrays.sort(starts, 0, samples);
        long origin = starts[samples / 2];
        try (var out = new JsonWriter(new OutputStreamWriter(
                new FileOutputStream("audio.json"), StandardCharsets.UTF_8))) {
            out.beginObject().name("version").value(1).name("id").value(id)
                    .name("epoch_us").value(epoch * 1000 + origin / 1000).name("uptime_ns").value(origin)
                    .name("rate").value(RATE).name("channels").value(2).name("frames").value(frames)
                    .name("anchors").value(samples)
                    .name("spread_us").value((starts[samples - 1] - starts[0]) / 1000)
                    .name("analysis_us").value(analysisNs / 1000)
                    .name("knock_frames").beginArray();
            for (int i = 0; i < hits; i++) out.value(knocks[i]);
            out.endArray().endObject();
        }
    }
}
