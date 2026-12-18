package cn.rokid.bridge;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;

/**
 * Alien Remote Control 的音箱端启动入口。旧的配网菜单已移除：打开应用只启动
 * 桥接服务、请求显示当前助手的动画，然后立即退出。配对由桌面端通过无线 ADB
 * 发起，其余调试命令仍可通过 intent 触发。
 *
 * 在这款 Alien 固件上，前台 Activity 会触发原厂 PortalActivity 的
 * terminate()，导致下一次唤醒后音箱“听不见”。因此这个页面从不常驻。
 */
public final class MainActivity extends Activity {

    public void onCreate(Bundle state) {
        super.onCreate(state);
        if (!dispatch(getIntent())) {
            serviceCommand("show_overlay", null);
            finish();
        }
    }

    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        if (!dispatch(intent)) {
            serviceCommand("show_overlay", null);
            finish();
        }
    }

    /** 返回 true 表示该 intent 已异步处理（配对流程）。 */
    private boolean dispatch(Intent intent) {
        if ("cn.rokid.bridge.PAIR".equals(intent.getAction())) {
            SetupChannel.open(getApplicationContext(), intent.getStringExtra("session"), new Runnable() {
                public void run() { runOnUiThread(new Runnable() {
                    public void run() { serviceCommand("reload", null); finish(); }
                }); }
            });
            return true;
        }
        Intent service = new Intent(this, BridgeService.class);
        String command = intent.getStringExtra("command");
        if (command == null && intent.getBooleanExtra("avatar", false)) {
            command = "show_overlay";
        }
        if (command != null && !command.isEmpty()) {
            service.putExtra("command", command);
            if (intent.getStringExtra("text") != null) {
                service.putExtra("text", intent.getStringExtra("text"));
            }
            if (intent.getStringExtra("state") != null) {
                service.putExtra("state", intent.getStringExtra("state"));
            }
            if (intent.getStringExtra("agent") != null) {
                service.putExtra("agent", intent.getStringExtra("agent"));
            }
        }
        startService(service);
        return false;
    }

    private void serviceCommand(String command, String text) {
        Intent intent = new Intent(this, BridgeService.class);
        intent.putExtra("command", command);
        if (text != null) intent.putExtra("text", text);
        startService(intent);
    }
}
