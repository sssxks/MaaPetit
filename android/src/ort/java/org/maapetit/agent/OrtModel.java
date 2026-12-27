package org.maapetit.agent;

import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import ai.onnxruntime.providers.NNAPIFlags;
import java.io.IOException;
import java.nio.FloatBuffer;
import java.util.Collections;
import java.util.EnumSet;

/** Optional reference backend, excluded entirely when all assets are compiled. */
final class OrtModel implements OnnxModel {
    private final OrtEnvironment env = OrtEnvironment.getEnvironment();
    // SessionOptions keeps custom libraries alive until the session closes.
    private final OrtSession.SessionOptions options = new OrtSession.SessionOptions();
    private final OrtSession session;
    private final String name;

    OrtModel(byte[] model, ScanOptions tuning, boolean shore, String profile) throws IOException {
        try {
            if (profile != null) options.enableProfiling(profile);
            if (tuning != null) {
                if (!tuning.spin()) options.addConfigEntry("session.intra_op.allow_spinning", "0");
                int threads = shore ? tuning.shoreThreads() : tuning.fishThreads();
                if (threads > 0) options.setIntraOpNumThreads(threads);
                if (shore && tuning.shore() != ScanOptions.Shore.CPU) {
                    var flags = EnumSet.of(NNAPIFlags.CPU_DISABLED);
                    if (tuning.shore() == ScanOptions.Shore.NNAPI_FP16) flags.add(NNAPIFlags.USE_FP16);
                    options.addNnapi(flags);
                } else if (!shore && BuildConfig.FISH_LOOKUP) {
                    options.registerCustomOpLibrary("libpetit_lookup.so");
                }
            }
            session = env.createSession(model, options);
        } catch (OrtException error) {
            options.close();
            throw new IOException(error);
        } catch (RuntimeException | Error error) {
            options.close();
            throw error;
        }
        name = session.getInputNames().iterator().next();
    }

    public Output run(FloatBuffer input, long[] shape) {
        try (var tensor = OnnxTensor.createTensor(env, input, shape);
             var result = session.run(Collections.singletonMap(name, tensor))) {
            var output = (OnnxTensor) result.get(0);
            return new Output(output.getFloatBuffer(), output.getInfo().getShape());
        } catch (OrtException error) {
            throw new IllegalStateException(error);
        }
    }

    public void segment(FloatBuffer input, long[] shape, FloatBuffer logits) {
        try (var images = OnnxTensor.createTensor(env, input, shape);
             var output = OnnxTensor.createTensor(env, logits, shape);
             var result = session.run(Collections.singletonMap(name, images),
                     Collections.singletonMap("logits", output))) {
            // The caller owns the pinned output.
        } catch (OrtException error) {
            throw new IllegalStateException(error);
        }
    }

    public String endProfiling() throws IOException {
        try { return session.endProfiling(); }
        catch (OrtException error) { throw new IOException(error); }
    }

    public void close() {
        try { session.close(); }
        catch (OrtException error) { throw new IllegalStateException(error); }
        finally { options.close(); }
    }
}
