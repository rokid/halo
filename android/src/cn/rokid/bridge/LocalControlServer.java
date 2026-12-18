package cn.rokid.bridge;

import org.json.JSONObject;
import java.io.BufferedReader;
import java.io.BufferedWriter;
import java.io.InputStreamReader;
import java.io.OutputStreamWriter;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** 局域网内的轻量控制端点，用于现场调试 Alien 音箱。 */
final class LocalControlServer {
    static final int PORT = 18768;
    private volatile boolean running;
    private ServerSocket server;
    private Thread acceptor;
    private final ExecutorService workers = Executors.newCachedThreadPool();
    private final BridgeService owner;

    LocalControlServer(BridgeService owner) { this.owner = owner; }

    synchronized void start() {
        if (running) return;
        running = true;
        acceptor = new Thread(new Runnable() { public void run() { loop(); } }, "rokid-control");
        acceptor.setDaemon(true);
        acceptor.start();
    }

    synchronized void stop() {
        running = false;
        if (server != null) try { server.close(); } catch (Exception ignored) {}
        if (acceptor != null) acceptor.interrupt();
        workers.shutdownNow();
        server = null;
        acceptor = null;
    }

    private void loop() {
        try {
            server = new ServerSocket(PORT, 8);
            while (running) {
                final Socket client = server.accept();
                workers.execute(new Runnable() { public void run() { handle(client); } });
            }
        } catch (Exception error) {
            if (running) owner.logExternal("control", "server: " + error);
        }
    }

    private void handle(Socket client) {
        try {
            client.setSoTimeout(5000);
            BufferedReader in = new BufferedReader(new InputStreamReader(client.getInputStream(), "UTF-8"));
            BufferedWriter out = new BufferedWriter(new OutputStreamWriter(client.getOutputStream(), "UTF-8"));
            String line = in.readLine();
            if (line == null || line.length() > 8192) return;
            JSONObject request = new JSONObject(line);
            JSONObject response = new JSONObject();
            response.put("ok", true);
            response.put("device_id", owner.discoveryDeviceId());
            String type = request.optString("type", "");
            if ("ping".equals(type)) {
                response.put("type", "pong");
            } else if ("light".equals(type)) {
                response = owner.controlLight(request);
            } else if ("get_info".equals(type)) {
                response.put("type", "info");
                response.put("apk_version", "0.4.3");
                response.put("control_port", PORT);
                response.put("capabilities", "light");
            } else {
                response.put("ok", false);
                response.put("error", "unsupported_command");
            }
            out.write(response.toString());
            out.write("\n");
            out.flush();
        } catch (SocketTimeoutException ignored) {
        } catch (Exception error) {
            owner.logExternal("control", "client: " + error);
        } finally {
            try { client.close(); } catch (Exception ignored) {}
        }
    }
}
