package cn.rokid.bridge;

import android.util.Base64;

import org.json.JSONObject;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.URLEncoder;
import java.security.SecureRandom;

/**
 * A deliberately small RFC6455 client for API 19.
 *
 * The PC side speaks plain ws:// and only needs text frames, ping/pong and
 * close. Keeping the implementation here avoids pulling OkHttp jars into the
 * dependency-free APK build.
 */
final class WsClient {
    interface Listener {
        void onOpen();

        void onMessage(JSONObject message);

        void onClose(Exception error);
    }

    private static final int MAX_FRAME = 4 * 1024 * 1024;
    private static final SecureRandom RANDOM = new SecureRandom();

    private final String host;
    private final int port;
    private final String sn;
    private final String account;
    private final Listener listener;
    private final Object sendLock = new Object();

    private Socket socket;
    private InputStream in;
    private OutputStream out;
    private volatile boolean closed = true;
    private byte[] continuation = new byte[0];

    WsClient(String host, int port, String sn, String account, Listener listener) {
        this.host = host;
        this.port = port;
        this.sn = sn == null ? "" : sn;
        this.account = account == null ? "" : account;
        this.listener = listener;
    }

    /** Does the HTTP upgrade and then blocks until the connection closes. */
    void connect(int timeoutMs) throws IOException {
        close();
        Socket peer = new Socket();
        try {
            peer.connect(new InetSocketAddress(host, port), timeoutMs);
            peer.setSoTimeout(timeoutMs);
            InputStream raw = new BufferedInputStream(peer.getInputStream());
            OutputStream writer = new BufferedOutputStream(peer.getOutputStream());

            byte[] nonce = new byte[16];
            RANDOM.nextBytes(nonce);
            String key = Base64.encodeToString(nonce, Base64.NO_WRAP);
            String path = "/?sn=" + URLEncoder.encode(sn, "UTF-8")
                    + "&account=" + URLEncoder.encode(account, "UTF-8");
            String request = "GET " + path + " HTTP/1.1\r\n"
                    + "Host: " + host + ":" + port + "\r\n"
                    + "Upgrade: websocket\r\n"
                    + "Connection: Upgrade\r\n"
                    + "Sec-WebSocket-Key: " + key + "\r\n"
                    + "Sec-WebSocket-Version: 13\r\n\r\n";
            writer.write(request.getBytes("US-ASCII"));
            writer.flush();

            String status = readResponseStatus(raw);
            if (!status.contains(" 101")) {
                throw new IOException("WebSocket upgrade failed: " + status.trim());
            }
            // A network switch can leave the TCP socket half-open: it stays in
            // ESTABLISHED but carries no data, so readLoop() would block forever
            // and onClose() would never fire to restart the reconnect loop. The
            // PC sends a WS ping every 10s, so a 35s read timeout is 3 missed
            // pings plus margin and will not trip a healthy connection.
            peer.setSoTimeout(35000);
            socket = peer;
            in = raw;
            out = writer;
            closed = false;
            continuation = new byte[0];
            listener.onOpen();
            readLoop();
        } catch (IOException error) {
            try {
                peer.close();
            } catch (IOException ignored) {
            }
            if (!closed) listener.onClose(error);
            throw error;
        }
    }

    void sendJson(JSONObject message) throws IOException {
        sendFrame(0x1, message.toString().getBytes("UTF-8"));
    }

    /** Send a proper WebSocket Close frame before dropping the socket. */
    void closeGracefully() {
        try {
            if (!closed && out != null) sendFrame(0x8, new byte[0]);
        } catch (IOException ignored) {
        }
        try {
            Thread.sleep(150);
        } catch (InterruptedException ignored) {
        }
        close();
    }

    void close() {
        closed = true;
        Socket peer = socket;
        socket = null;
        in = null;
        out = null;
        if (peer != null) {
            try {
                peer.close();
            } catch (IOException ignored) {
            }
        }
    }

    private static String readResponseStatus(InputStream input) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        int previous = -1;
        while (bytes.size() < 8192) {
            int value = input.read();
            if (value < 0) break;
            bytes.write(value);
            if (previous == '\r' && value == '\n'
                    && bytes.size() >= 4) {
                byte[] all = bytes.toByteArray();
                int length = all.length;
                if (all[length - 4] == '\r' && all[length - 3] == '\n'
                        && all[length - 2] == '\r' && all[length - 1] == '\n') break;
            }
            previous = value;
        }
        String text = bytes.toString("ISO-8859-1");
        int end = text.indexOf("\r\n");
        return end < 0 ? text : text.substring(0, end);
    }

    private void readLoop() throws IOException {
        while (!closed) {
            int first = in.read();
            if (first < 0) throw new IOException("socket closed by peer");
            boolean fin = (first & 0x80) != 0;
            int opcode = first & 0x0f;

            int second = in.read();
            if (second < 0) throw new IOException("truncated frame header");
            boolean masked = (second & 0x80) != 0;
            long length = second & 0x7f;
            if (length == 126) {
                length = readUnsignedShort();
            } else if (length == 127) {
                length = readLong();
            }
            if (length < 0 || length > MAX_FRAME) {
                throw new IOException("frame too large: " + length);
            }
            byte[] mask = null;
            if (masked) {
                mask = readFully(4);
            }
            byte[] payload = readFully((int) length);
            if (mask != null) {
                for (int i = 0; i < payload.length; i++) {
                    payload[i] = (byte) (payload[i] ^ mask[i % 4]);
                }
            }

            if (opcode == 0x8) {
                throw new IOException("received close frame");
            }
            if (opcode == 0x9) {
                sendFrame(0xA, payload);
                continue;
            }
            if (opcode == 0xA) continue;

            if (opcode == 0x0) {
                byte[] merged = new byte[continuation.length + payload.length];
                System.arraycopy(continuation, 0, merged, 0, continuation.length);
                System.arraycopy(payload, 0, merged, continuation.length, payload.length);
                continuation = merged;
            } else if (opcode == 0x1) {
                continuation = payload;
            } else {
                continue;
            }
            if (!fin) continue;

            byte[] complete = continuation;
            continuation = new byte[0];
            try {
                listener.onMessage(new JSONObject(new String(complete, "UTF-8")));
            } catch (Exception error) {
                // A malformed frame must not kill the transport.
            }
        }
    }

    private int readUnsignedShort() throws IOException {
        byte[] bytes = readFully(2);
        return ((bytes[0] & 0xff) << 8) | (bytes[1] & 0xff);
    }

    private long readLong() throws IOException {
        byte[] bytes = readFully(8);
        long value = 0;
        for (byte b : bytes) value = (value << 8) | (b & 0xff);
        return value;
    }

    private byte[] readFully(int count) throws IOException {
        byte[] bytes = new byte[count];
        int offset = 0;
        while (offset < count) {
            int read = in.read(bytes, offset, count - offset);
            if (read < 0) throw new IOException("truncated frame payload");
            offset += read;
        }
        return bytes;
    }

    private void sendFrame(int opcode, byte[] payload) throws IOException {
        if (closed || out == null) throw new IOException("WebSocket is not connected");
        int header;
        byte[] lengthBytes;
        if (payload.length < 126) {
            header = 2;
            lengthBytes = new byte[0];
        } else if (payload.length <= 65535) {
            header = 4;
            lengthBytes = new byte[]{(byte) ((payload.length >>> 8) & 0xff), (byte) (payload.length & 0xff)};
        } else {
            header = 10;
            lengthBytes = new byte[8];
            long length = payload.length;
            for (int i = 7; i >= 0; i--) {
                lengthBytes[i] = (byte) (length & 0xff);
                length >>>= 8;
            }
        }
        byte[] mask = new byte[4];
        RANDOM.nextBytes(mask);
        byte[] frame = new byte[header + 4 + payload.length];
        frame[0] = (byte) (0x80 | opcode);
        if (header == 2) {
            frame[1] = (byte) (0x80 | payload.length);
        } else if (header == 4) {
            frame[1] = (byte) (0x80 | 126);
            frame[2] = lengthBytes[0];
            frame[3] = lengthBytes[1];
        } else {
            frame[1] = (byte) (0x80 | 127);
            System.arraycopy(lengthBytes, 0, frame, 2, 8);
        }
        System.arraycopy(mask, 0, frame, header, 4);
        for (int i = 0; i < payload.length; i++) {
            frame[header + 4 + i] = (byte) (payload[i] ^ mask[i % 4]);
        }
        synchronized (sendLock) {
            if (closed || out == null) throw new IOException("WebSocket is not connected");
            out.write(frame);
            out.flush();
        }
    }
}
