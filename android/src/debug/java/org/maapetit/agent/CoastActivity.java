package org.maapetit.agent;

import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.os.RemoteException;
import android.view.View;
import android.widget.Button;
import android.widget.TextView;
import java.text.DateFormat;
import java.util.Date;
import rikka.shizuku.Shizuku;

public final class CoastActivity extends Activity {
    private TextView state;
    private Button connect;
    private View actions;

    private enum Mode {
        PROBE("probe", R.string.last_probe),
        CAST("cast", R.string.last_cast),
        PATROL("patrol", R.string.last_patrol);

        final String argument;
        final int label;

        Mode(String argument, int label) {
            this.argument = argument;
            this.label = label;
        }

        static int lastLabel(SharedPreferences prefs) {
            String saved = prefs.getString("mode", null);
            if (saved == null) return prefs.getBoolean("cast", false) ? CAST.label : PROBE.label;
            for (Mode mode : values()) {
                if (mode.argument.equals(saved)) return mode.label;
            }
            return R.string.last_unknown;
        }
    }

    private final Shizuku.OnBinderReceivedListener connected = this::refresh;
    private final Shizuku.OnBinderDeadListener disconnected = this::refresh;
    private final Shizuku.OnRequestPermissionResultListener permission = (code, grant) -> refresh();

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.coast);
        state = findViewById(R.id.state);
        actions = findViewById(R.id.actions);
        connect = findViewById(R.id.connect);

        findViewById(R.id.flower).setOnClickListener(v ->
                startActivity(new Intent(this, FlowerActivity.class)));
        connect.setOnClickListener(v -> {
            if (!Shizuku.pingBinder()) {
                state.setText(R.string.start_service);
            } else if (Shizuku.shouldShowRequestPermissionRationale()) {
                state.setText(R.string.allow_service);
            } else {
                Shizuku.requestPermission(1);
            }
        });
        findViewById(R.id.probe).setOnClickListener(v -> begin(Mode.PROBE));
        findViewById(R.id.cast).setOnClickListener(v -> begin(Mode.CAST));
        findViewById(R.id.patrol).setOnClickListener(v -> begin(Mode.PATROL));
        Shizuku.addBinderReceivedListenerSticky(connected);
        Shizuku.addBinderDeadListener(disconnected);
        Shizuku.addRequestPermissionResultListener(permission);
    }

    @Override protected void onResume() {
        super.onResume();
        refresh();
    }

    private void refresh() {
        boolean up = Shizuku.pingBinder();
        boolean allowed = up && Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED;
        connect.setVisibility(allowed ? View.GONE : View.VISIBLE);
        actions.setVisibility(allowed ? View.VISIBLE : View.GONE);
        state.setText(allowed ? R.string.connected : up ? R.string.authorize : R.string.offline);
        var prefs = getSharedPreferences("coastal", MODE_PRIVATE);
        long stamp = prefs.getLong("time", 0);
        TextView label = findViewById(R.id.last_run);
        if (stamp > 0) {
            String time = DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.MEDIUM)
                    .format(new Date(stamp));
            label.setText(getString(Mode.lastLabel(prefs), time));
        }
        TextView result = findViewById(R.id.result);
        result.setText(prefs.getString("last", getString(R.string.empty)));
    }

    private void begin(Mode mode) {
        Intent game = getPackageManager().getLaunchIntentForPackage("com.HoYoverse.Planet");
        if (game == null || !Shizuku.pingBinder()) {
            state.setText(R.string.no_game);
            return;
        }
        try {
            // Shizuku 13.6 on HyperOS 3 crashes before a UserService constructor
            // runs. Use the server's process API for this fixed command only.
            var server = moe.shizuku.server.IShizukuService.Stub.asInterface(Shizuku.getBinder());
            // A failed shell launch must not leave an old catch on screen as the new result.
            if (!getSharedPreferences("coastal", MODE_PRIVATE).edit()
                    .putLong("time", System.currentTimeMillis()).putString("mode", mode.argument)
                    .putString("last", getString(R.string.interrupted)).commit()) {
                state.setText(R.string.launch_failed);
                return;
            }
            startActivity(game);
            // Instrumentation restarts this app. Its UiAutomation connection is
            // owned by am, so am must outlive the launcher's binder connection.
            String command = "/system/bin/am instrument -w -e mode " + mode.argument
                    + " -e source launcher org.maapetit.flower.preview/org.maapetit.agent.CoastalRun"
                    + " </dev/null >/dev/null 2>&1 &";
            server.newProcess(new String[]{"/system/bin/sh", "-c", command}, null, null);
        } catch (RemoteException | RuntimeException error) {
            state.setText(R.string.launch_failed);
            android.util.Log.e("MaaPetit", "Launch failed", error);
        }
    }

    @Override protected void onDestroy() {
        Shizuku.removeBinderReceivedListener(connected);
        Shizuku.removeBinderDeadListener(disconnected);
        Shizuku.removeRequestPermissionResultListener(permission);
        super.onDestroy();
    }
}
