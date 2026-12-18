package cn.rokid.bridge;

import android.content.Context;
import android.net.Credentials;
import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.util.AtomicFile;
import org.json.JSONObject;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.util.Timer;
import java.util.TimerTask;

/** 一次性的 ADB 转发配网会话，由 Alien 音箱自己写入私有配置。 */
final class SetupChannel {
    static void open(final Context context, final String session, final Runnable ready) {
        if (session == null || !session.matches("[0-9a-f]{32}")) return;
        new Thread(new Runnable() {
            public void run() {
                LocalServerSocket server = null;
                Timer timer = new Timer(true);
                try {
                    server = new LocalServerSocket("rokid.setup." + session);
                    final LocalServerSocket listener = server;
                    timer.schedule(new TimerTask() {
                        public void run() { try { listener.close(); } catch (Exception ignored) {} }
                    }, 20000);
                    LocalSocket peer = server.accept();
                    try {
                        Credentials credentials = peer.getPeerCredentials();
                        if (credentials.getUid() != 0 && credentials.getUid() != 2000) return;
                        peer.setSoTimeout(5000);
                        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                        InputStream input = peer.getInputStream();
                        int b;
                        while ((b = input.read()) >= 0 && b != '\n' && bytes.size() < 2048) bytes.write(b);
                        if (b != '\n') return;
                        JSONObject config = new JSONObject(bytes.toString("UTF-8"));
                        String sn = config.optString("sn", "").trim();
                        if (!sn.matches("[A-Za-z0-9._-]{1,128}")) return;
                        config.put("sn", sn);
                        if (!config.has("ws_host")) return;
                        String wsHost = config.getString("ws_host")
                                .replaceFirst("^wss?://", "")
                                .replaceFirst("/.*$", "")
                                .trim();
                        int wsPort = config.optInt("ws_port", 18766);
                        if (!wsHost.matches("[A-Za-z0-9.-]+") || wsPort < 1 || wsPort > 65535) return;
                        config.put("ws_host", wsHost);
                        config.put("ws_port", wsPort);
                        if (!config.has("account")) config.put("account", "rokid");
                        if (!config.has("backend")) config.put("backend", "llm");
                        config.put("enabled", true);
                        AtomicFile file = new AtomicFile(new File(context.getFilesDir(), "config.json"));
                        FileOutputStream output = file.startWrite();
                        try {
                            output.write(config.toString().getBytes("UTF-8"));
                            file.finishWrite(output);
                        } catch (Exception e) {
                            file.failWrite(output);
                            throw e;
                        }
                        ready.run();
                        peer.getOutputStream().write("OK\n".getBytes("UTF-8"));
                    } finally { peer.close(); }
                } catch (Exception ignored) {
                    // The Mac reports an incomplete handshake and can start a fresh session.
                } finally {
                    timer.cancel();
                    if (server != null) try { server.close(); } catch (Exception ignored) {}
                }
            }
        }, "bridge-setup").start();
    }
}
