package org.maapetit.agent;

import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.IntBuffer;

/** An exclusively owned Rust session. Input/output pointers are borrowed until the next call. */
class NativeModel implements AutoCloseable {
    static final int FISH = 1, COAST = 2, RETICLE = 3, TEXT_LINE = 4;
    static final int COAST_NNAPI = 5, COAST_NNAPI_FP16 = 6, FISH_NNAPI = 7;

    interface Agent extends Library {
        Pointer maapetit_model_new_v1(byte[] data, int length, int kind, int threads, int profile);
        int maapetit_model_accelerated_v1(Pointer session);
        Pointer maapetit_model_input_v1(Pointer session, int count);
        Pointer maapetit_model_run_v1(Pointer session, int count);
        int maapetit_fish_detect_v1(Pointer session, IntBuffer pixels, int length, float[] boxes, int capacity);
        int maapetit_coastal_pair_v1(Pointer fish, Pointer coast, IntBuffer view, int bytes,
                float[] boxes, int capacity, byte[] mask, int maskLength, long[] times);
        int maapetit_model_profile_v1(Pointer session, byte[] data, int capacity);
        void maapetit_model_free_v1(Pointer session);
    }

    static final Agent API = Native.load("petit_agent", Agent.class);
    private final String profile;
    private Pointer session;

    NativeModel(byte[] model, int kind, int threads, String profile) throws IOException {
        this.profile = profile;
        session = API.maapetit_model_new_v1(model, model.length, kind, threads, profile == null ? 0 : 1);
        if (session == null) throw new IOException("Cannot load compiled image model " + kind);
    }

    final Pointer handle() {
        if (session == null) throw new IllegalStateException("Image model closed");
        return session;
    }

    final Pointer input(int count) {
        Pointer data = API.maapetit_model_input_v1(handle(), count);
        if (data == null) throw new IllegalStateException("Unexpected model input size");
        return data;
    }

    final Pointer run(int count) {
        Pointer data = API.maapetit_model_run_v1(handle(), count);
        if (data == null) throw new IllegalStateException("Inference failed or unexpected output size");
        return data;
    }

    public final String finishProfile() throws IOException {
        int size = API.maapetit_model_profile_v1(handle(), null, 0);
        if (size <= 0 || profile == null) throw new IOException("Model profiling is disabled");
        byte[] bytes = new byte[size];
        if (API.maapetit_model_profile_v1(handle(), bytes, size) != size)
            throw new IOException("Incomplete model profile");
        String path = profile + "-petit.json";
        try (FileOutputStream stream = new FileOutputStream(path)) { stream.write(bytes); }
        return path;
    }

    @Override public final void close() {
        if (session != null) API.maapetit_model_free_v1(session);
        session = null;
    }
}
