package org.maapetit.agent;

import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Pointer;

final class PatrolCore implements AutoCloseable, PatrolLoop.Planner {
    interface Agent extends Library {
        int maapetit_shore_v1(byte[] mask, int length, float[] out);
        Pointer maapetit_patrol_new_v1();
        int maapetit_patrol_step_v1(Pointer patrol, int ready, float[] shore, float[] fish, int stalled, float[] out);
        void maapetit_patrol_free_v1(Pointer patrol);
    }
    private static final Agent API = Native.load("petit_agent", Agent.class);
    private Pointer patrol = API.maapetit_patrol_new_v1();

    static PatrolLoop.Shore measure(byte[] mask) {
        float[] out = new float[4];
        int code = API.maapetit_shore_v1(mask, mask.length, out);
        if (code < 0) throw new IllegalArgumentException("Invalid coast mask");
        return code == 0 ? null : new PatrolLoop.Shore(out[0], out[1], out[2], out[3] != 0);
    }

    @Override public PatrolLoop.Order next(PatrolLoop.Scene scene) {
        var shore = scene.shore();
        var fish = scene.target();
        float[] out = new float[2];
        int code = API.maapetit_patrol_step_v1(patrol, scene.ready() ? 1 : 0,
                shore == null ? null : new float[]{shore.x(), shore.y(), shore.distance(), shore.pier() ? 1 : 0},
                fish == null ? null : new float[]{fish.x(), fish.y()}, scene.stalled() ? 1 : 0, out);
        if (code < 0) throw new IllegalStateException("Invalid patrol observation");
        return new PatrolLoop.Order(PatrolLoop.Action.values()[code], out[0], out[1]);
    }

    @Override public void close() {
        API.maapetit_patrol_free_v1(patrol);
        patrol = null;
    }
}
