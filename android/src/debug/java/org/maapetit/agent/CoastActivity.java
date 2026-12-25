package org.maapetit.agent;

import android.app.Activity;

import android.content.Intent;

import android.content.pm.PackageManager;
import android.os.Bundle;

import android.os.RemoteException;
import android.view.View;
import android.widget.Button;
import android.widget.TextView;
import rikka.shizuku.Shizuku;

public final class CoastActivity extends Activity {
    private TextView state;
    private Button probe, cast, connect;

    private final Shizuku.OnBinderReceivedListener connected = this::refresh;
    private final Shizuku.OnBinderDeadListener disconnected = this::refresh;
    private final Shizuku.OnRequestPermissionResultListener permission = (code, grant) -> refresh();

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        getWindow().getDecorView().setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR);
        setContentView(R.layout.coast);
        state = findViewById(R.id.state);
        cast = findViewById(R.id.cast);
        probe = findViewById(R.id.probe);
        connect = findViewById(R.id.connect);

        findViewById(R.id.flower).setOnClickListener(v ->
                startActivity(new Intent(this, FlowerActivity.class)));
        connect.setOnClickListener(v -> {
            if (!Shizuku.pingBinder()) {
                state.setText("请先启动 Shizuku，再返回此页");
            } else if (Shizuku.shouldShowRequestPermissionRationale()) {
                state.setText("请在 Shizuku 的授权应用中允许 MaaPetit");
            } else {
                Shizuku.requestPermission(1);
            }
        });
        probe.setOnClickListener(v -> begin(false));
        cast.setOnClickListener(v -> begin(true));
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
        probe.setVisibility(allowed ? View.VISIBLE : View.GONE);
        cast.setVisibility(allowed ? View.VISIBLE : View.GONE);
        state.setText(allowed ? "Shizuku 已连接" : up ? "等待 Shizuku 授权" : "Shizuku 未连接");
        TextView result = findViewById(R.id.result);
        result.setText(getSharedPreferences("coastal", MODE_PRIVATE).getString("last", "暂无记录"));
    }

    private void begin(boolean doCast) {
        Intent game = getPackageManager().getLaunchIntentForPackage("com.HoYoverse.Planet");
        if (game == null || !Shizuku.pingBinder()) {
            state.setText("请检查星布谷地和 Shizuku");
            return;
        }
        try {
            // Shizuku 13.6 on HyperOS 3 crashes before a UserService constructor
            // runs. Use the server's process API for this fixed command only.
            var server = moe.shizuku.server.IShizukuService.Stub.asInterface(Shizuku.getBinder());
            startActivity(game);
            // Instrumentation restarts this app. Its UiAutomation connection is
            // owned by am, so am must outlive the launcher's binder connection.
            String mode = doCast ? "cast" : "probe";
            String command = "/system/bin/am instrument -w -e mode " + mode
                    + " -e source launcher org.maapetit.flower.preview/org.maapetit.agent.CoastalRun"
                    + " </dev/null >/dev/null 2>&1 &";
            server.newProcess(new String[]{"/system/bin/sh", "-c", command}, null, null);
        } catch (RemoteException | RuntimeException error) {
            state.setText("未能启动任务，请检查 Shizuku");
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
