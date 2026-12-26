package org.maapetit.agent;

import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;
import java.io.FileOutputStream;
import java.io.IOException;

/** The Rust session owns both the input tensor and the predictions. */
final class NativeFish implements CoastalModels.Fish {
    interface Agent extends Library {
        Pointer maapetit_fish_new_v1(byte[] model, int length, int threads, int profile);
        int maapetit_fish_detect_v1(Pointer session, int[] pixels, int length, float[] boxes, int capacity);
        int maapetit_fish_profile_v1(Pointer session, byte[] data, int capacity);
        void maapetit_fish_free_v1(Pointer session);
    }

    private static final Agent API = Native.load("petit_agent", Agent.class);
    private final String profile;
    private Pointer session;

    NativeFish(byte[] model, int threads, String profile) throws IOException {
        this.profile = profile;
        session = API.maapetit_fish_new_v1(model, model.length, threads == 0 ? 3 : threads, profile == null ? 0 : 1);
        if (session == null) throw new IOException("Cannot load compiled fish model");
    }

    @Override public int detect(int[] pixels, float[] boxes) {
        return API.maapetit_fish_detect_v1(session, pixels, pixels.length * Integer.BYTES, boxes, boxes.length / 6);
    }

    @Override public String finishProfile() throws IOException {
        int size = API.maapetit_fish_profile_v1(session, null, 0);
        if (size <= 0 || profile == null) throw new IOException("Fish profiling is disabled");
        byte[] bytes = new byte[size];
        if (API.maapetit_fish_profile_v1(session, bytes, size) != size)
            throw new IOException("Incomplete fish profile");
        String path = profile + "-petit.json";
        try (FileOutputStream stream = new FileOutputStream(path)) { stream.write(bytes); }
        return path;
    }

    @Override public void close() {
        if (session != null) API.maapetit_fish_free_v1(session);
        session = null;
    }
}
