package org.maapetit.agent;

import java.io.IOException;
import java.nio.FloatBuffer;

/** Only mixed and reference builds supply an ONNX session factory. */
interface OnnxModel extends AutoCloseable {
    interface Factory {
        OnnxModel open(byte[] model, ScanOptions tuning, boolean shore, String profile) throws IOException;
    }

    record Output(FloatBuffer scores, long[] shape) {}

    Output run(FloatBuffer input, long[] shape);
    void segment(FloatBuffer input, long[] shape, FloatBuffer logits);
    String endProfiling() throws IOException;
    @Override void close();
}
