package org.maapetit.agent;

import android.graphics.Bitmap;

final class TouchCoast implements PatrolLoop.Coast {
    interface Fishing { PatrolLoop.Result cast() throws Exception; }
    private final TouchGame game;
    private final CoastalCore core;
    private final CoastalModels models;
    private final CoastMask segmenter;
    private final Fishing fishing;
    private int[] last;
    private boolean walked;
    private PatrolLoop.Target candidate;

    TouchCoast(TouchGame game, CoastalCore core, CoastalModels models, CoastMask segmenter, Fishing fishing) {
        this.game = game;
        this.core = core;
        this.models = models;
        this.segmenter = segmenter;
        this.fishing = fishing;
    }

    @Override public long now() { return game.now(); }
    @Override public void settle() { game.delay(360); }
    @Override public PatrolLoop.Result cast() throws Exception {
        // The initial bobber follows avatar yaw, not the camera. Finish walking
        // towards the fish so it starts on water where the reticle is detectable.
        if (candidate == null) throw new IllegalStateException("目标已丢失");
        float dx = (candidate.x() - 0.5f) * 1280;
        float dy = Math.min(-120, candidate.y() * 720 - 420);
        double scale = 210 / Math.hypot(dx, dy);
        game.swipe(440, 780, (int)(440 + dx*scale), (int)(780 + dy*scale), 130, 280);
        game.delay(550);
        return fishing.cast();
    }

    @Override public void walk(float x, float y, boolean brief) {
        double length = Math.hypot(x, y);
        if (!(length > 0)) throw new IllegalArgumentException("Invalid walk direction");
        game.swipe(440, 780, (int)(440 + 225*x/length), (int)(780 + 225*y/length), 180, brief ? 650 : 1430);
        walked = true;
        settle();
    }

    @Override public void turn(float degrees) {
        int dx = Math.round(degrees * 6.6f);
        game.swipe(1340, 480, 1340 + dx, 480, 430, 0);
        game.delay(1100);
    }

    // Compare terrain below the horizon, omitting character and controls.
    private boolean stalled(Bitmap frame) {
        int[] samples = new int[16 * 8];
        int diff = 0;
        for (int i = 0; i < samples.length; i++) {
            int pixel = frame.getPixel(308 + (i%16)*43, 316 + (i/16)*30);
            samples[i] = ((pixel>>16 & 255) + 2*(pixel>>8 & 255) + (pixel & 255))/4;
            if (last != null) diff += Math.abs(last[i] - samples[i]);
        }
        last = samples;
        boolean stuck = walked && diff < 4 * samples.length;
        walked = false;
        return stuck;
    }

    @Override public PatrolLoop.Scene scan() throws Exception {
        Bitmap frame = game.frame();
        try {
            if ((core.observe(frame) & CoastalCore.READY) == 0)
                return new PatrolLoop.Scene(false, null, null, false);
            boolean stuck = stalled(frame);
            byte[] mask = segmenter.segment(core);
            var shore = PatrolCore.measure(mask);
            PatrolLoop.Target target = null;
            if (shore != null) {
                for (var fish : models.detect(core).fish()) {
                    int x = (int)(fish.cx()/4), y = (int)(fish.cy()*192/720);
                    if (x < 0 || x >= 320 || y < 0 || y >= 192 || mask[y*320+x] != 1) continue;
                    if (fish.cy() < 90 || fish.cy() > 410 || fish.distance() > 445) continue;
                    target = new PatrolLoop.Target((float)fish.cx()/1280, (float)fish.cy()/720);
                    break;
                }
            }
            candidate = target;
            return new PatrolLoop.Scene(true, shore, target, stuck);
        } finally {
            frame.recycle();
        }
    }
}
