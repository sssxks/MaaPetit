package org.maapetit.agent;

import android.app.Activity;
import android.app.Instrumentation;
import android.app.UiAutomation;
import android.graphics.Bitmap;
import android.os.Bundle;
import android.view.accessibility.AccessibilityNodeInfo;
import android.util.Log;

/** Debug APK only. A single, explicitly requested field test. */
public final class CoastalRun extends Instrumentation {
    private Bundle args;

    @Override public void onCreate(Bundle arguments) {
        args = arguments == null ? new Bundle() : arguments;
        start();
    }

    @Override public void onStart() {
        Bundle result = new Bundle();
        int code = Activity.RESULT_OK;
        try {
            result.putString("result", run(args.getString("mode", "probe")));
        } catch (Exception | LinkageError e) {
            code = Activity.RESULT_CANCELED;
            result.putString("failure", Log.getStackTraceString(e));
        }
        finish(code, result);
    }

    private String run(String mode) throws Exception {
        if (!"probe".equals(mode)) throw new IllegalArgumentException("Expected probe");
        UiAutomation ui = getUiAutomation(UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        requireGame(ui);
        Bitmap image = ui.takeScreenshot();
        if (image == null) throw new IllegalStateException("No screen capture");
        try {
            return image.getWidth() + "x" + image.getHeight();
        } finally {
            image.recycle();
        }
    }

    private static void requireGame(UiAutomation ui) {
        AccessibilityNodeInfo root = ui.getRootInActiveWindow();
        if (root == null || !"com.HoYoverse.Planet".contentEquals(
                String.valueOf(root.getPackageName()))) {
            throw new IllegalStateException("Open the game in the foreground");
        }
    }
}
