package org.maapetit.agent;

import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.RemoteException;
import rikka.shizuku.Shizuku;

/** The command line never contains WebView input, inventory or plan data. */
enum GameTask {
    PROBE("probe"), CAST("cast"), PATROL("patrol"),
    FOOD_SCAN("food-scan"), FOOD_SELECT("food-select");

    final String mode;
    GameTask(String mode) { this.mode = mode; }

    void launch(Activity activity) throws RemoteException {
        Intent game = activity.getPackageManager().getLaunchIntentForPackage("com.HoYoverse.Planet");
        if (game == null || !Shizuku.pingBinder()
                || Shizuku.checkSelfPermission() != PackageManager.PERMISSION_GRANTED)
            throw new IllegalStateException(activity.getString(R.string.no_game));

        // On HyperOS 3, Shizuku 13.6 crashes before a UserService constructor
        // runs. The am process must outlive the activity restarted by instrumentation.
        var server = moe.shizuku.server.IShizukuService.Stub.asInterface(Shizuku.getBinder());
        activity.startActivity(game);
        String options = this == PATROL ? " -e route island" : "";
        String command = "/system/bin/am instrument -w -e mode " + mode + options
                + " -e source launcher org.maapetit.flower.preview/org.maapetit.agent.CoastalRun"
                + " </dev/null >/dev/null 2>&1 &";
        server.newProcess(new String[]{"/system/bin/sh", "-c", command}, null, null);
    }
}
