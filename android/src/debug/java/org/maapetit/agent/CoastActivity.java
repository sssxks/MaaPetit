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
import android.widget.SeekBar;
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
        findViewById(R.id.patrol).setOnClickListener(v -> configurePatrol());
        findViewById(R.id.back).setOnClickListener(v -> refresh());
        Shizuku.addBinderReceivedListenerSticky(connected);
        Shizuku.addBinderDeadListener(disconnected);
        Shizuku.addRequestPermissionResultListener(permission);
    }

    @Override protected void onResume() {
        super.onResume();
        refresh();
    }

    private SeekBar option(int id, int labelId, int template, int value, int min, int max) {
        SeekBar bar = findViewById(id);
        TextView label = findViewById(labelId);
        bar.setMin(min);
        bar.setMax(max);
        bar.setProgress(value);
        bar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            public void onProgressChanged(SeekBar view, int progress, boolean fromUser) {
                label.setText(progress == 0 ? getString(R.string.patrol_no_food) : getString(template, progress));
            }
            public void onStartTrackingTouch(SeekBar view) {}
            public void onStopTrackingTouch(SeekBar view) {}
        });
        label.setText(value == 0 ? getString(R.string.patrol_no_food) : getString(template, value));
        return bar;
    }

    private void configurePatrol() {
        int[] limits = NativeRun.limits();
        SeekBar casts = option(R.id.casts, R.id.casts_label, R.string.patrol_casts, limits[0], 1, limits[3]);
        SeekBar minutes = option(R.id.minutes, R.id.minutes_label, R.string.patrol_minutes, limits[1]/60, 1, limits[4]/60);
        SeekBar food = option(R.id.food, R.id.food_label, R.string.patrol_food, limits[2], 0, limits[5]);
        actions.setVisibility(View.GONE);
        findViewById(R.id.summary).setVisibility(View.GONE);
        findViewById(R.id.patrol_options).setVisibility(View.VISIBLE);
        findViewById(R.id.start_patrol).setOnClickListener(v -> begin(Mode.PATROL,
                new NativeRun.Patrol(casts.getProgress(), minutes.getProgress()*60, food.getProgress())));
    }

    private void refresh() {
        findViewById(R.id.summary).setVisibility(View.VISIBLE);
        findViewById(R.id.patrol_options).setVisibility(View.GONE);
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
        begin(mode, null);
    }

    private void begin(Mode mode, NativeRun.Patrol patrol) {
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
            // Only validated decimal integers and fixed mode names enter the shell command.
            String options = patrol == null ? "" : " -e casts " + patrol.casts()
                    + " -e seconds " + patrol.seconds()
                    + (patrol.meals() == 0 ? "" : " -e meals " + patrol.meals());
            String command = "/system/bin/am instrument -w -e mode " + mode.argument + options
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
