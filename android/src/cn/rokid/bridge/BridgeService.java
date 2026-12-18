package cn.rokid.bridge;

import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.ServiceConnection;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.hardware.Camera;
import android.media.AudioManager;
import android.media.MediaPlayer;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Parcel;
import android.os.PowerManager;
import android.os.SystemClock;
import android.os.Vibrator;
import android.util.Log;
import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.FileWriter;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Alien Remote Control 的音箱端常驻桥接服务，连接若琪外星人与桌面端控制台。
 *
 * 职责：
 * <ul>
 *   <li>监听 Rokid 事件总线，接收唤醒与识别结果；</li>
 *   <li>把用户说的话通过 WebSocket 转发给桌面端 / LLM Agent；</li>
 *   <li>执行桌面端下发的命令，并用固件 TTS 朗读回复；</li>
 *   <li>抑制原厂语音，避免与当前助手抢答。</li>
 * </ul>
 *
 * 这里刻意使用普通后台 Service：不获取焦点、不自行打开窗口。 Alien 固件上如果有
 * 前台 Activity 占住屏幕，原厂 PortalActivity 会调用 terminate()，导致下一次
 * 唤醒后音箱“听不见”。
 */
public final class BridgeService extends Service {

    static final String TAG = "RokidBridge";

    /** Cache of packageName -> whether it is a user-installed non-system, non-Rokid third-party app. */
    private final java.util.HashMap<String, Boolean> thirdPartyPkgCache =
            new java.util.HashMap<String, Boolean>();

    /** Screen state, agent id and the line shown under the character. */
    static volatile String uiState = "idle";
    static volatile String uiText = "喊若琪，直接问";
    static volatile String uiAgent = "";
    static volatile String hostStatus = "未连接";

    private RokidBus bus;
    private RokidTts tts;
    private FactorySpeechGuard speechGuard;
    private WakeWords wakeWords;
    private AvatarView overlay;
    private RoundVoiceView roundOverlay;
    private android.view.WindowManager windows;
    private final Handler main = new Handler();
    private volatile GestureCamera gestureCamera;

    private boolean gestureActive() {
        GestureCamera camera = gestureCamera;
        return camera != null && camera.active();
    }

    /** 当前是否有语音输出正在占用音箱。 */
    private boolean speechActive() {
        return "speaking".equals(uiState) || currentTtsId > 0 || audioPlaying;
    }

    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    /** A card app holds the foreground; the character stays off the screen. */
    private volatile boolean cardForeground = false;

    private volatile boolean alive = true, enabled = false;
    private volatile String base = "", token = "";
    private volatile long cursor = -1;
    private volatile int currentTtsId = 0;
    private Runnable pendingTtsDone = null;
    private Runnable pendingCardSpeech;
    private Runnable pendingSpeak;
    /** Set only by a real wake event while speech is playing. */
    private volatile boolean micArmed = false;
    private Runnable listeningTimeout = null;

    /** WebSocket mode. This build has no HTTP command poll. */
    private volatile boolean wsEnabled = false;
    private static volatile boolean wsReady = false;
    /** PC asked us to go away gracefully; do not reconnect in this process. */
    private static volatile boolean shutdownRequested = false;
    private volatile String wsHost = "", wsAccount = "rokid", wsBackend = "llm", deviceSn = "";
    private volatile int wsPort = 18766;
    /** Process-wide so two service instances cannot open two sockets. */
    private static volatile WsClient wsClient;
    private static volatile Thread transportThread;
    /** Invalidates older reconnect loops after a config reload. */
    private static volatile long transportGeneration = 0;
    /** Only one WS reader thread per process, even across service instances. */
    private static final Object WS_OWNER_LOCK = new Object();
    private static volatile Thread wsOwner = null;
    private static volatile String pendingChatId = "";
    private static long chatNumber = 0;
    /** The firmware emits the same sentence on two events; keep only one. */
    private volatile String lastAsrText = "";
    private volatile long lastAsrAt = 0;

    /**
     * Alien 自带的音频通道。音频片段经带鉴权的命令通道下载到缓存目录，再作为本地
     * 文件交给 MediaPlayer：Android 4.4 无法可靠地直接播放局域网 URL，网络 URL
     * 也无法携带桌面端的 token。
     *
     * 刻意不使用 AudioRecord：在这台 Alien 上打开录音流会让整个音频子系统死锁，
     * 连原厂 TTS 也会一起卡住。
     */
    private volatile MediaPlayer audioPlayer = null;
    private volatile File audioFile = null;
    private volatile String audioPlayId = "";
    private volatile boolean audioPlaying = false;
    /** A loaded clip held at its current position by a pause command. */
    private volatile boolean audioPaused = false;
    private volatile IBinder volumeServiceBinder;
    private volatile boolean volumeServiceBound = false;
    private final ServiceConnection volumeServiceConnection = new ServiceConnection() {
        @Override public void onServiceConnected(ComponentName name, IBinder service) {
            volumeServiceBinder = service;
            volumeServiceBound = service != null;
            log("volume", "bound to " + name.flattenToShortString());
        }

        @Override public void onServiceDisconnected(ComponentName name) {
            volumeServiceBinder = null;
            volumeServiceBound = false;
            log("volume", "service disconnected");
            if (alive && !shutdownRequested) {
                main.postDelayed(new Runnable() {
                    @Override public void run() {
                        if (alive && !shutdownRequested && volumeServiceBinder == null) {
                            bindVolumeService();
                        }
                    }
                }, 1000L);
            }
        }
    };
    /** Replaces the character overlay for the duration of one song. */
    private NowPlayingView nowPlaying = null;
    /** Gesture record-shelf music browser overlay (sits above NowPlayingView). */
    private VinylBrowserView vinylBrowser = null;
    private final VinylSwipeDetector vinylSwipeDetector = new VinylSwipeDetector();
    private VinylSessionCoordinator vinylCoordinator = null;
    private JSONObject pendingVinylOpenPayload = null;
    private BroadcastReceiver screenOffReceiver = null;
    private LocalControlServer controlServer = null;
    private BroadcastReceiver networkReceiver = null;
    private final ExecutorService browserNetWorker = Executors.newSingleThreadExecutor();
    private final ExecutorService photoWorker = Executors.newSingleThreadExecutor();
    /** Circular 320dp camera preview + 3-2-1 countdown overlay for take_photo / capture_photo. */
    private PhotoCaptureView photoCaptureView = null;
    private PowerManager.WakeLock photoWakeLock = null;
    private final GestureCamera.ForegroundConsumer vinylGestureConsumer =
            new GestureCamera.ForegroundConsumer() {
                @Override
                public boolean isConsuming() {
                    return isVinylBrowserOpen();
                }

                @Override
                public boolean onGestureFrame(int cameraSession, String gesture,
                                              float palmX, float palmY, long nowMs) {
                    return vinylCoordinator != null
                            && vinylCoordinator.onGestureFrame(gesture, palmX, palmY, nowMs);
                }

                @Override
                public void onCameraStopped(int cameraSession, String reason) {
                    if (vinylCoordinator != null) {
                        vinylCoordinator.onCameraStopped(reason);
                    }
                }
            };

    private boolean isVinylBrowserOpen() {
        return vinylCoordinator != null && vinylCoordinator.isOpen();
    }
    /** General query-app card: opaque, drawn natively, always on top. */
    private MiniAppCardView miniCard = null;
    private String miniCardId = "";
    private long miniCardGeneration = 0L;
    private long miniCardExpiresAtMs = 0L;
    private String miniCardInstance = "";
    private Runnable miniExpireTask = null;
    private PowerManager.WakeLock miniCardWakeLock = null;
    private static final long MIN_CARD_WAKE_MS = 2000L;
    private static final long MAX_CARD_WAKE_MS = 12000L;
    private PowerManager.WakeLock vinylWakeLock = null;
    private long vinylOpenedAtMs = 0L;
    private long vinylBrowserToken = 0L;
    private String prewarmedCoverTitle = "";
    private static final long VINYL_WAKE_HOLD_MS = 300000L;
    private static final long VINYL_WAKE_GRACE_MS = 1500L;
    private static final int VINYL_CONFIRM_READ_TIMEOUT_MS = 30000;
    /** Roon is display-only: no MediaPlayer, audio leaves via its AirPlay zone. */
    private volatile boolean roonShowing = false;
    private volatile String roonCoverPath = "";
    /** Lyrics found by the host for the Roon track. Sent once per song,
     *  then reused while the 5-second seek refreshes redraw the screen. */
    private volatile long[] roonLyricTimes = new long[0];
    private volatile String[] roonLyricLines = new String[0];
    /**
     * When Roon is paused or stopped the screen still shows the last track,
     * but the speaker must be allowed to fall back to its character and go
     * to sleep. Ten seconds after playback stops the display-only screen is
     * torn down. A resume within the window cancels the pending hide.
     */
    private static final long ROON_IDLE_HIDE_MS = 10000L;
    private final Handler roonHandler = new Handler(Looper.getMainLooper());
    private Runnable roonHideTask = null;
    // Lossless local tracks are routinely 30-100 MB. The old 24 MB cut-off
    // was meant for online clips and silently killed most of the library.
    private static final long MAX_AUDIO_BYTES = 256L * 1024 * 1024;
    private static final long MAX_IMAGE_BYTES = 8L * 1024 * 1024;
    private String bootId = "";
    private final String deviceSession = UUID.randomUUID().toString();
    private long eventNumber = 0;

    /**
     * The text that failed to play.
     *
     * The factory's TTS engine can wedge: once a request is cancelled while
     * it is already in flight, every later request times out after exactly
     * twenty seconds and the engine never recovers on its own. The text is
     * kept so it can be replayed once the engine works again.
     */
    private volatile String pendingSpeech = "";
    private volatile int ttsFailures = 0;
    private volatile long lastTtsFailureAt = 0;

    public IBinder onBind(Intent intent) {
        return null;
    }

    public void onCreate() {
        super.onCreate();
        shutdownRequested = false;
        uiState = "idle";
        uiText = "喊若琪，直接问";
        if (isNativeAgent(uiAgent)) uiAgent = "";
        readConfig();
        controlServer = new LocalControlServer(this);
        controlServer.start();

        try {
            networkReceiver = new BroadcastReceiver() {
                @Override public void onReceive(Context context, Intent intent) {
                    log("network", "network changed; reconnecting saved Mac " + wsHost + ":" + wsPort);
                    if (wsEnabled) startTransport(true);
                }
            };
            IntentFilter filter = new IntentFilter();
            filter.addAction("android.net.conn.CONNECTIVITY_CHANGE");
            registerReceiver(networkReceiver, filter);
        } catch (Exception error) {
            log("error", "network receiver: " + error);
        }

        // The wake words are registered on the speaker's own engine. Bind
        // once; the polling loop below keeps the list in step with the
        // settings on the computer.
        wakeWords = new WakeWords(this, new WakeWords.Logger() {
            public void log(String tag, String message) {
                BridgeService.this.log(tag, message);
            }
        });
        wakeWords.connect();

        bindVolumeService();

        tts = new RokidTts(this, new RokidTts.Listener() {
            public void state(String state, int id, int error) {
                log("tts", state + " id=" + id + " error=" + error);
                if ("speaking".equals(state)) uiState = "speaking";
                if ("playback_done".equals(state) || "playback_stopped".equals(state)) {
                    // A wake may already have moved us into "listening"; do
                    // not let the cancellation callback overwrite it.
                    if (!"listening".equals(uiState)) {
                        uiState = "done";
                        if (pendingTtsDone != null) main.removeCallbacks(pendingTtsDone);
                        pendingTtsDone = new Runnable() {
                            @Override public void run() {
                                pendingTtsDone = null;
                                if ("done".equals(uiState)) {
                                    uiState = "idle";
                                    uiText = "喊若琪，直接问";
                                }
                            }
                        };
                        main.postDelayed(pendingTtsDone, 2000L);
                    }
                    if (id == currentTtsId) {
                        currentTtsId = 0;
                        pendingSpeech = "";
                        ttsFailures = 0;
                    }
                }
                if ("tts_error".equals(state)) {
                    uiState = "error";
                    if (id == currentTtsId) currentTtsId = 0;
                    onTtsFailed(error);
                }
                if ("tts_disconnected".equals(state)) {
                    // The service process is gone. It comes back on its own
                    // (PERSISTENT), so rebind and replay what was lost.
                    onTtsServiceRestarted();
                }
                if ("tts_connected".equals(state)) {
                    onTtsConnected();
                }
                if (state.startsWith("playback") || "tts_error".equals(state)) {
                    JSONObject event = new JSONObject();
                    try {
                        event.put("type", state);
                        event.put("tts_id", id);
                        event.put("error", error);
                    } catch (Exception ignored) {
                    }
                    post(event);
                }
            }
        });
        try {
            tts.connect();
        } catch (Exception error) {
            log("error", "TTS bind: " + error);
        }

        speechGuard = new FactorySpeechGuard(this, tts, new FactorySpeechGuard.Listener() {
            public void record(String message) {
                log("guard", message);
            }
            public void asr(String text) {
                forwardAsr(text, "firmware_log");
            }
        });
        speechGuard.start();

        bus = new RokidBus(new RokidBus.Listener() {
            public void event(String action, int flags, android.os.Bundle bundle) {
                handleEvent(action, flags, bundle);
            }
        });
        try {
            String descriptor = bus.connect(new String[]{
                    "com.rokid.server.Siren.Event",
                    "com.rokid.server.Siren.Asr.Event",
                    "com.rokid.server.Siren.Nlp.Event",
                    "com.rokid.action.siren.state",
                    "com.rokid.server.executor.event",
                    "com.rokid.server.rkspeech.event"});
            log("bus", "registered " + descriptor);
        } catch (Exception error) {
            log("error", "bus: " + error);
        }
        vinylCoordinator = new VinylSessionCoordinator(
                vinylSwipeDetector, createVinylHostAdapter());

        screenOffReceiver = new BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent intent) {
                if (Intent.ACTION_SCREEN_OFF.equals(intent != null ? intent.getAction() : null)) {
                    main.post(new Runnable() {
                        @Override
                        public void run() {
                            if (vinylCoordinator != null && vinylCoordinator.isOpen()) {
                                log("music_browser", "screen off: closing browser cleanly");
                                vinylCoordinator.onBackgrounded();
                            }
                        }
                    });
                }
            }
        };
        try {
            registerReceiver(screenOffReceiver, new IntentFilter(Intent.ACTION_SCREEN_OFF));
        } catch (Exception error) {
            log("error", "screenOffReceiver: " + error);
            screenOffReceiver = null;
        }

        // Cards come and go without asking the bridge: watch the foreground
        // so the character never covers a factory card's own UI.
        // Show the selected round UI immediately. The visual idle state must not
        // depend on the Mac WS welcome frame; WS reconnects independently.
        if (!isNativeAgent(uiAgent) || isRoundAgent(uiAgent)) {
            main.post(new Runnable() {
                @Override public void run() { showAvatar(); }
            });
        }
        main.post(cardWatcher);
    }

    public int onStartCommand(Intent intent, int flags, int id) {
        if (intent != null) {
            String action = intent.getStringExtra("command");
            if ("reload".equals(action)) {
                WsClient old = wsClient;
                if (old != null) old.close();
                pendingChatId = "";
                wsReady = false;
                readConfig();
                cursor = -1;
                bootId = "";
                startTransport(true);
            }
            if ("show_overlay".equals(action)) showAvatar();
            if ("state".equals(action) || "display".equals(action)) {
                String requestedState = intent.getStringExtra("state");
                String requestedAgent = intent.getStringExtra("agent");
                if (requestedState != null) uiState = requestedState;
                if (requestedAgent != null) uiAgent = requestedAgent;
                String requestedText = intent.getStringExtra("text");
                if (requestedText != null) uiText = requestedText;
                if ("display".equals(action) && isNativeAgent(uiAgent)) hideAvatar();
                else showAvatar();
            }
            if ("hide_overlay".equals(action)) hideAvatar();
            if ("speak".equals(action)) {
                final String text = intent.getStringExtra("text");
                if (text != null) main.post(new Runnable() {
                    public void run() {
                        speak(text);
                    }
                });
            }
            // adb-testable WS chat without waiting for the wake word:
            // am start -n cn.rokid.bridge/.MainActivity --es command chat_test --es text 你好
            if ("chat_test".equals(action)) {
                final String text = intent.getStringExtra("text");
                if (text != null && !text.trim().isEmpty()) {
                    worker.execute(new Runnable() {
                        public void run() { chat(text.trim(), wsBackend); }
                    });
                }
            }
            // Debug/inspection entry, like show_overlay and speak above:
            // adb can push one card command without asking the host or the
            // speaker to say anything. Used to verify rendering on the panel.
            if ("miniapp_card".equals(action)) {
                final String raw = intent.getStringExtra("card");
                if (raw != null) main.post(new Runnable() {
                    @Override
                    public void run() {
                        try {
                            handleCommand(new JSONObject(raw));
                        } catch (Exception error) {
                            log("error", "miniapp debug: " + error);
                        }
                    }
                });
            }
            // Write the current card as a PNG in the app's private files
            // dir. screencap cannot see overlay windows on this firmware.
            // Replay the ring entrance animation on the card already up.
            // No data change, no sound: adb can show the motion again.
            if ("miniapp_replay".equals(action)) {
                main.post(new Runnable() {
                    @Override
                    public void run() {
                        if (miniCard == null) return;
                        miniCard.replay();
                        log("miniapp", "animation replayed");
                    }
                });
            }
            // Freeze the spring at a normalised progress for frame-by-frame
            // inspection: --es command miniapp_seek --es progress 0.24
            if ("miniapp_seek".equals(action)) {
                final String rawProgress = intent.getStringExtra("progress");
                main.post(new Runnable() {
                    @Override
                    public void run() {
                        if (miniCard == null) return;
                        float u = 0f;
                        try {
                            if (rawProgress != null) {
                                u = Float.parseFloat(rawProgress);
                            }
                        } catch (NumberFormatException ignored) {
                        }
                        miniCard.seek(u);
                        log("miniapp", "seek " + u);
                    }
                });
            }
            if ("miniapp_snapshot".equals(action)) {
                main.post(new Runnable() {
                    @Override
                    public void run() {
                        if (miniCard == null) return;
                        android.graphics.Bitmap bitmap = miniCard.snapshot();
                        java.io.FileOutputStream out = null;
                        try {
                            out = openFileOutput("miniapp_snapshot.png",
                                    MODE_PRIVATE);
                            bitmap.compress(
                                    android.graphics.Bitmap.CompressFormat.PNG,
                                    100, out);
                            log("miniapp", "snapshot written");
                        } catch (Exception error) {
                            log("error", "miniapp snapshot: " + error);
                        } finally {
                            if (out != null) {
                                try {
                                    out.close();
                                } catch (Exception ignored) {
                                }
                            }
                            bitmap.recycle();
                        }
                    }
                });
            }
            if ("music_browser".equals(action)) {
                final String raw = intent.getStringExtra("payload");
                if (raw != null) main.post(new Runnable() {
                    @Override
                    public void run() {
                        try {
                            handleMusicBrowser(new JSONObject(raw));
                        } catch (Exception error) {
                            log("error", "music_browser debug: " + error);
                        }
                    }
                });
            }
            if ("music_browser_snapshot".equals(action)) {
                main.post(new Runnable() {
                    @Override
                    public void run() {
                        if (vinylBrowser == null) return;
                        android.graphics.Bitmap bitmap = vinylBrowser.snapshot();
                        java.io.FileOutputStream out = null;
                        try {
                            out = openFileOutput("music_browser_snapshot.png",
                                    MODE_PRIVATE);
                            bitmap.compress(
                                    android.graphics.Bitmap.CompressFormat.PNG,
                                    100, out);
                            log("music_browser", "snapshot written");
                        } catch (Exception error) {
                            log("error", "music_browser snapshot: " + error);
                        } finally {
                            if (out != null) {
                                try {
                                    out.close();
                                } catch (Exception ignored) {
                                }
                            }
                            bitmap.recycle();
                        }
                    }
                });
            }
            if ("stop".equals(action)) {
                stopSelf();
                return START_NOT_STICKY;
            }
        }
        // One WS transport per service start, including the reload that
        // follows pairing. onCreate must not start a second one.
        startTransport();
        // Survive a device reboot or a low-memory kill: the factory wake word
        // must keep working.
        return START_STICKY;
    }

    private void readConfig() {
        try {
            File file = new File(getFilesDir(), "config.json");
            if (!file.exists()) {
                log("config", "observer mode; no config.json");
                wsEnabled = false;
                return;
            }
            JSONObject config = new JSONObject(readAll(new FileInputStream(file)));
            token = config.optString("token", "");
            deviceSn = config.optString("sn", "").trim();
            // Pairing writes "enabled": true. A complete host+SN config is
            // an explicit opt-in; token is no longer used for WS auth.
            enabled = config.optBoolean("enabled", true);

            String agent = config.optString("agent", "");
            String backendCfg = config.optString("backend", "llm").trim().toLowerCase();
            if (!agent.isEmpty()) uiAgent = agent;
            else if (uiAgent.isEmpty()) {
                if ("qoder".equals(backendCfg)) uiAgent = "qoder";
                else if ("workbuddy".equals(backendCfg)) uiAgent = "workbuddy";
                else uiAgent = "hermes";
            }

            String configured = config.optString("ws_host", "").trim();
            wsEnabled = enabled && !deviceSn.isEmpty() && !configured.isEmpty();
            if (wsEnabled) {
                String value = configured.replaceFirst("^wss?://", "").replaceFirst("/.*$", "");
                int colon = value.lastIndexOf(':');
                if (colon > 0 && value.substring(colon + 1).matches("\\d+")) {
                    wsHost = value.substring(0, colon);
                    wsPort = Integer.parseInt(value.substring(colon + 1));
                } else {
                    wsHost = value;
                    wsPort = config.optInt("ws_port", 18766);
                }
                wsAccount = config.optString("account", deviceSn);
                wsBackend = config.optString("backend", "llm");
                wsReady = false;
                hostStatus = "等待主机";
            } else {
                wsHost = "";
                wsAccount = "rokid";
                wsBackend = "llm";
            }
            log("config", "loaded; ws=" + wsEnabled + " target=" + wsHost + ":" + wsPort);
        } catch (Exception error) {
            enabled = false;
            wsEnabled = false;
            log("error", "config: " + error);
        }
    }

    private void handleEvent(String action, int flags, android.os.Bundle bundle) {
        JSONObject all = bundleToJson(bundle);
        String debug = all.toString();
        log("voice_event", "action=" + action + " flags=" + flags
                + " prop=" + bundle.getInt("prop", -1)
                + " event=" + bundle.getInt("event", -1)
                + " state=" + bundle.getString("state")
                + " nlp=" + bundle.getString("nlp")
                + " uiState=" + uiState + " bundle=" + debug);
        log("asr_debug", action + ": " + debug.substring(0, Math.min(debug.length(), 1200)));

        if (action.equals("com.rokid.server.Siren.Event")) {
            int prop = bundle.getInt("prop", -1);
            if (prop == 108 || prop == 109) {
                log("wake", "打断当前播报并开启收音");
                stopSpeaking();
                // Ignore a reply that belongs to the interrupted round.
                pendingChatId = "";
                micArmed = true;
                if (speechGuard != null) {
                    speechGuard.stopPlayback();
                    speechGuard.wake(prop);
                }
                if (!gestureActive()) uiState = "listening";
                post(obj("type", "wake"));
            }
        }
        if ("com.rokid.server.rkspeech.event".equals(action)
                && bundle.getInt("event", -1) != 1) return;

        String text = findText(bundle.getString("nlp"));
        if (text.isEmpty()) text = findText(all);
        if (!text.isEmpty()) forwardAsr(text, action);
    }

    /** The firmware emits the same sentence twice; forward it only once. */
    private synchronized void forwardAsr(String text, String source) {
        if (text == null || text.trim().isEmpty() || "null".equalsIgnoreCase(text.trim())) {
            log("asr", "empty final result from " + source + "; returning idle");
            micArmed = false;
            if ("listening".equals(uiState)) {
                uiState = "idle";
                uiText = "说若琪唤醒";
            }
            return;
        }
        if (speechActive() && !micArmed) {
            log("asr", "ignored during speech until wake: " + text + " from " + source);
            return;
        }
        micArmed = false;
        long now = SystemClock.elapsedRealtime();
        if (text.equals(lastAsrText) && now - lastAsrAt < 3000) {
            log("asr", "duplicate skipped from " + source + ": " + text);
            return;
        }
        lastAsrText = text;
        lastAsrAt = now;
        log("asr", "from " + source + ": " + text);
        sendText(text, source);
    }

    /** Walk a JSON tree looking for the recognised sentence. */
    static String findText(Object value) {
        return findText(value, 0);
    }

    private static String findText(Object value, int depth) {
        if (value == null || depth > 6) return "";
        if (value instanceof String) {
            String text = ((String) value).trim();
            if (text.startsWith("{") || text.startsWith("[")) {
                try {
                    return findText(new org.json.JSONTokener(text).nextValue(), depth + 1);
                } catch (Exception ignored) {
                }
            }
            return "";
        }
        if (value instanceof JSONObject) {
            JSONObject object = (JSONObject) value;
            for (String key : new String[]{"asr", "asr_text", "asrText", "recognizedString",
                    "recognized_text", "query", "text", "content", "sentence"}) {
                Object found = object.opt(key);
                if (found instanceof String && !((String) found).trim().isEmpty()) {
                    return ((String) found).trim();
                }
            }
            for (String key : new String[]{"request", "input", "slots", "nlp", "data", "response"}) {
                String found = findText(object.opt(key), depth + 1);
                if (!found.isEmpty()) return found;
            }
        } else if (value instanceof JSONArray) {
            JSONArray array = (JSONArray) value;
            for (int i = 0; i < array.length(); i++) {
                String found = findText(array.opt(i), depth + 1);
                if (!found.isEmpty()) return found;
            }
        }
        return "";
    }

    private void sendText(String text, String source) {
        // Every recognised sentence reaches the PC. Local gesture side
        // effects still run here, but they never swallow the transcript.
        if (gestureActive() && SpeechGate.stopsGesture(text)) {
            main.post(new Runnable() {
                @Override public void run() {
                    if (vinylCoordinator != null) {
                        vinylCoordinator.onGestureStopCommand();
                    } else if (gestureActive()) {
                        gestureCamera.stop();
                    }
                }
            });
        }
        chat(text, wsBackend);
    }

    /** Kept as a no-op so legacy call sites compile without any HTTP channel. */
    private synchronized void post(final JSONObject event) {
    }

    private void startTransport() {
        startTransport(false);
    }

    /** Only one reader thread process-wide; reload forces old socket closed. */
    private void startTransport(boolean force) {
        synchronized (WS_OWNER_LOCK) {
            Thread previous = transportThread;
            if (!force && previous != null && previous.isAlive()) return;
            WsClient old = wsClient;
            if (old != null) old.close();
            wsClient = null;
            if (previous != null && previous.isAlive()) previous.interrupt();
            final long generation = ++transportGeneration;
            shutdownRequested = false;
            wsOwner = null;
            transportThread = new Thread(new Runnable() {
                public void run() {
                    wsLoop(generation);
                }
            }, "rokid-ws");
            transportThread.start();
        }
    }

    /** Reconnecting WebSocket transport; all replies arrive on the reader thread. */
    private void wsLoop(final long generation) {
        Thread self = Thread.currentThread();
        synchronized (WS_OWNER_LOCK) {
            if (wsOwner != null && wsOwner != self && wsOwner.isAlive()) {
                log("ws", "another transport owns the socket; this loop exits");
                return;
            }
            wsOwner = self;
        }
        try {
            int delay = 600;
            while (alive && wsEnabled && !shutdownRequested && generation == transportGeneration) {
                final WsClient[] holder = new WsClient[1];
                final WsClient client = new WsClient(wsHost, wsPort, deviceSn, wsAccount,
                        new WsClient.Listener() {
                            public void onOpen() {
                                log("ws", "connected to " + wsHost + ":" + wsPort);
                            }

                            public void onMessage(JSONObject message) {
                                if ("shutdown".equals(message.optString("type", ""))) {
                                    shutdownRequested = true;
                                    uiAgent = "none";
                                    WsClient shutdownClient = holder[0];
                                    try {
                                        if (shutdownClient != null) {
                                            shutdownClient.sendJson(new JSONObject().put("type", "shutdown_ack"));
                                        }
                                    } catch (Exception ignored) {
                                    }
                                    log("ws", "PC requested shutdown; closing WS and UI");
                                    main.post(new Runnable() {
                                        @Override public void run() {
                                            hideAllUi();
                                        }
                                    });
                                    if (shutdownClient != null) shutdownClient.closeGracefully();
                                    return;
                                }
                                handleWsMessage(message);
                            }

                            public void onClose(Exception error) {
                                if (wsClient == holder[0]) {
                                    wsReady = false;
                                    hostStatus = "等待主机";
                                }
                                log("ws", "closed: " + error);
                            }
                        });
                holder[0] = client;
                wsClient = client;
                try {
                    client.connect(5000);
                } catch (Exception error) {
                    if (alive && wsEnabled && generation == transportGeneration) {
                        log("ws", "connect failed: " + error);
                    }
                } finally {
                    if (wsClient == client) {
                        wsClient = null;
                        wsReady = false;
                        pendingChatId = "";
                    }
                }
                if (!alive || !wsEnabled || shutdownRequested || generation != transportGeneration) return;
                try {
                    Thread.sleep(delay);
                } catch (InterruptedException ignored) {
                    return;
                }
                delay = Math.min(delay * 2, 15000);
            }
        } finally {
            synchronized (WS_OWNER_LOCK) {
                if (wsOwner == self) wsOwner = null;
            }
        }
    }

    /** One recognised sentence becomes one chat request; one reply is spoken. */
    private synchronized void chat(String text, String backend) {
        if (!wsReady || wsClient == null) {
            hostStatus = "等待主机";
            uiState = "error";
            uiText = "还没有连接上主机";
            log("ws_send", "dropped (wsReady=" + wsReady + ", host=" + hostStatus + "): " + text);
            return;
        }
        String id = deviceSession + "-c" + (++chatNumber);
        pendingChatId = id;
        uiState = "thinking";
        uiText = "正在思考…";
        try {
            JSONObject frame = obj("type", "chat");
            frame.put("request_id", id);
            frame.put("text", text);
            frame.put("backend", backend == null || backend.isEmpty() ? wsBackend : backend);
            log("ws_send", frame.toString());
            wsClient.sendJson(frame);
        } catch (Exception error) {
            pendingChatId = "";
            hostStatus = "连接失败";
            uiState = "error";
            uiText = "请求没有发出去";
            log("ws", "chat failed: " + error);
        }
    }

    private void handleWsMessage(final JSONObject message) {
        String type = message.optString("type");
        if ("backend_changed".equals(type)) {
            final String backend = message.optString("backend", "").trim().toLowerCase();
            final String previous = message.optString("previous_backend", "");
            final String nextAgent;
            if ("qoder".equals(backend)) nextAgent = "qoder";
            else if ("workbuddy".equals(backend)) nextAgent = "workbuddy";
            else if ("llm".equals(backend)) nextAgent = "hermes";
            else {
                log("backend", "ignored unknown backend_changed: " + backend);
                return;
            }
            log("backend", "changed " + previous + " -> " + backend + ", agent=" + nextAgent);
            main.post(new Runnable() {
                @Override public void run() {
                    uiAgent = nextAgent;
                    if (isRoundAgent(uiAgent) || !isNativeAgent(uiAgent)) showAvatar();
                }
            });
            return;
        }
        if ("welcome".equals(type)) {
            wsReady = true;
            hostStatus = "已连接";
            final String welcomeBackend = message.optString("backend", "").trim().toLowerCase();
            main.post(new Runnable() {
                public void run() {
                    if ("qoder".equals(welcomeBackend)) uiAgent = "qoder";
                    else if ("workbuddy".equals(welcomeBackend)) uiAgent = "workbuddy";
                    else if ("llm".equals(welcomeBackend) && isNativeAgent(uiAgent)) uiAgent = "hermes";
                    if (isRoundAgent(uiAgent) || !isNativeAgent(uiAgent)) showAvatar();
                }
            });
            return;
        }
        if ("close_bridge_app".equals(type)) {
            log("debug_command", message.toString());
            closeBridgeApp(message);
            return;
        }
        if ("set_volume".equals(type) || "take_photo".equals(type)
                || "capture_photo".equals(type) || "get_photo_resolutions".equals(type)) {
            log("debug_command", message.toString());
            handleCommand(message);
            return;
        }
        if ("delta".equals(type)) {
            if (message.optString("request_id").equals(pendingChatId)) {
                uiState = "thinking";
            }
            return;
        }
        if ("reply".equals(type)) {
            if (!message.optString("request_id").equals(pendingChatId)) return;
            final String text = message.optString("text");
            pendingChatId = "";
            main.post(new Runnable() {
                public void run() {
                    uiState = "thinking";
                    if (isRoundAgent(uiAgent) || !isNativeAgent(uiAgent)) showAvatar();
                    uiText = text;
                    speak(text);
                }
            });
            return;
        }
        if ("error".equals(type)) {
            if (pendingChatId.isEmpty() || !message.optString("request_id").equals(pendingChatId)) return;
            pendingChatId = "";
            main.post(new Runnable() {
                public void run() {
                    uiState = "error";
                    uiText = "主机回复失败";
                }
            });
            log("ws", "server error: " + message.optString("message"));
        }
    }

    private void handleCommand(JSONObject command) {
        String type = command.optString("type");
        if ("state".equals(type) || "display".equals(type)) {
            uiState = command.optString("state", "idle");
            uiAgent = command.optString("agent", uiAgent);
            if (command.has("text")) uiText = command.optString("text");
            if ("display".equals(type)) {
                // No assistant character on duty ("none", nothing selected,
                // or the direct line) means the native screen: the
                // factory's own character shows and this overlay must not
                // cover it with anything.
                if (isNativeAgent(uiAgent)) hideAvatar();
                else showAvatar();
            }
        }
        if ("speak".equals(type)) {
            String text = command.optString("text", "");
            uiText = text;
            String cardId = command.optString("card_id", "");
            if (!cardId.isEmpty()) {
                speakForCard(text, cardId, command.optLong("expires_at_ms"));
                return;
            }
            speak(text);
            // A broadcast that belongs to no assistant character must not
            // bring the overlay back -- the native screen stays.
            String agent = command.optString("agent", uiAgent);
            if (!isNativeAgent(agent)) showAvatar();
        }
        if ("stop_speaking".equals(type)) stopSpeaking();
        if ("audio".equals(type)) {
            playAudio(command.optString("url", ""),
                      command.optString("title", ""),
                      command.optString("artist", ""),
                      command.optString("cover", ""),
                      command.optJSONArray("lyrics"));
        }
        if ("stop_audio".equals(type)) stopAudio(true);
        if ("pause_audio".equals(type)) pauseAudio();
        if ("resume_audio".equals(type)) resumeAudio();
        if ("set_volume".equals(type)) applyVolume(command);
        if ("capture_photo".equals(type)) capturePhoto(command);
        if ("get_photo_resolutions".equals(type)) photoResolutions(command);
        if ("roon_now".equals(type)) showRoonNowPlaying(command);
        if ("music_browser".equals(type)) handleMusicBrowser(command);
        if ("miniapp_card".equals(type)) handleMiniAppCard(command);
        if ("close_bridge_app".equals(type)) {
            closeBridgeApp(command);
            return;
        }
        if ("take_photo".equals(type)) {
            String action = command.optString("action", "").trim().toLowerCase();
            if ("stop".equals(action)) {
                main.post(new Runnable() {
                    @Override public void run() {
                        closePhotoCapture();
                    }
                });
                if (vinylCoordinator != null && vinylCoordinator.isOpen()) {
                    vinylCoordinator.onGestureStopCommand();
                } else if (gestureCamera != null) {
                    gestureCamera.stop();
                }
                if (!command.optString("command_id", "").trim().isEmpty()) {
                    sendCommandResult(commandResult(command, true));
                }
                return;
            }
            double ts = command.optDouble("timestamp", 0);
            if (ts > 0) {
                double age = System.currentTimeMillis() / 1000.0 - ts;
                if (age > 30) {
                    log("photo", "dropped stale take_photo age=" + age);
                    sendCommandResult(commandError(command, "command_expired"));
                    return;
                }
            }
            capturePhoto(command);
            return;
        }
        if ("notification".equals(type)) uiText = command.optString("text", "");
    }

    private void photoResolutions(JSONObject command) {
        if (gestureActive()) {
            sendCommandResult(commandError(command, "camera_busy"));
            return;
        }
        JSONObject result = commandResult(command, true);
        try {
            JSONArray resolutions = new JSONArray();
            Camera camera = Camera.open(0);
            try {
                for (Camera.Size size : camera.getParameters().getSupportedPictureSizes()) {
                    if (size.width > 0 && size.height > 0) {
                        resolutions.put(new JSONObject().put("width", size.width).put("height", size.height));
                    }
                }
            } finally {
                camera.release();
            }
            result.put("resolutions", resolutions);
        } catch (Exception error) {
            result = commandError(command, "camera_unavailable");
            log("error", "photo resolutions: " + error);
        }
        sendCommandResult(result);
    }

    private void closeBridgeApp(JSONObject command) {
        log("ws", "PC requested close_bridge_app; hiding UI and stopping service");
        if (!command.optString("command_id", "").trim().isEmpty()) {
            sendCommandResult(commandResult(command, true));
        }
        shutdownRequested = true;
        uiAgent = "none";
        WsClient client = wsClient;
        try {
            if (client != null) {
                client.sendJson(new JSONObject().put("type", "shutdown_ack"));
            }
        } catch (Exception ignored) {
        }
        main.post(new Runnable() {
            @Override public void run() {
                hideAllUi();
                stopSelf();
            }
        });
        if (client != null) client.closeGracefully();
    }

    private void hideAllUi() {
        stopSpeaking();
        closePhotoCapture();
        hideVinylBrowser();
        releaseVinylWakeLock();
        hideMiniCard();
        releaseMiniCardWakeLock();
        hideNowPlaying();
        hideAvatar();
    }

    private void acquirePhotoWakeLock() {
        releasePhotoWakeLock();
        try {
            PowerManager pm = (PowerManager) getSystemService(POWER_SERVICE);
            if (pm != null) {
                @SuppressWarnings("deprecation")
                PowerManager.WakeLock wl = pm.newWakeLock(
                        PowerManager.SCREEN_BRIGHT_WAKE_LOCK | PowerManager.ACQUIRE_CAUSES_WAKEUP,
                        "RokidBridge:Photo");
                wl.setReferenceCounted(false);
                wl.acquire(20000L);
                photoWakeLock = wl;
            }
        } catch (Exception error) {
            log("error", "photo wakelock: " + error);
        }
    }

    private void releasePhotoWakeLock() {
        PowerManager.WakeLock wl = photoWakeLock;
        photoWakeLock = null;
        if (wl != null) {
            try { if (wl.isHeld()) wl.release(); } catch (Exception ignored) {}
        }
    }

    private void closePhotoCapture() {
        PhotoCaptureView view = photoCaptureView;
        photoCaptureView = null;
        if (view != null) {
            view.close();
            try {
                if (windows != null) windows.removeView(view);
            } catch (Exception ignored) {}
        }
        releasePhotoWakeLock();
    }

    private void capturePhoto(final JSONObject command) {
        if (gestureActive() || photoCaptureView != null) {
            sendCommandResult(commandError(command, "camera_busy"));
            return;
        }
        final int requestedWidth = command.optInt("width", 0);
        final int requestedHeight = command.optInt("height", 0);
        main.post(new Runnable() {
            @Override public void run() {
                if (!alive || shutdownRequested) {
                    photoWorker.execute(new Runnable() {
                        @Override public void run() {
                            sendCommandResult(commandError(command, "service_stopped"));
                        }
                    });
                    return;
                }
                if (gestureActive() || photoCaptureView != null) {
                    photoWorker.execute(new Runnable() {
                        @Override public void run() {
                            sendCommandResult(commandError(command, "camera_busy"));
                        }
                    });
                    return;
                }
                acquirePhotoWakeLock();
                final PhotoCaptureView[] ref = new PhotoCaptureView[1];
                PhotoCaptureView view = new PhotoCaptureView(BridgeService.this, requestedWidth, requestedHeight,
                        new PhotoCaptureView.Host() {
                            @Override public void onPhotoCaptured(final byte[] jpeg) {
                                final PhotoCaptureView current = ref[0];
                                final int w = current != null ? current.photoWidth() : requestedWidth;
                                final int h = current != null ? current.photoHeight() : requestedHeight;
                                log("photo", "captured ui photo " + w + "x" + h + " bytes=" + jpeg.length);
                                photoWorker.execute(new Runnable() {
                                    @Override public void run() {
                                        try {
                                            JSONObject image = new JSONObject();
                                            image.put("type", "image");
                                            image.put("command_id", command.optString("command_id", ""));
                                            if (w > 0) image.put("width", w);
                                            if (h > 0) image.put("height", h);
                                            image.put("data", android.util.Base64.encodeToString(jpeg, android.util.Base64.NO_WRAP));
                                            sendCommandResult(image);
                                            JSONObject result = commandResult(command, true);
                                            if (w > 0) result.put("width", w);
                                            if (h > 0) result.put("height", h);
                                            result.put("bytes", jpeg.length);
                                            sendCommandResult(result);
                                            main.post(new Runnable() {
                                                @Override public void run() {
                                                    if (current != null && photoCaptureView == current) {
                                                        current.markSent();
                                                    }
                                                }
                                            });
                                        } catch (Exception error) {
                                            log("error", "send photo: " + error);
                                            sendCommandResult(commandError(command, "photo_failed"));
                                            main.post(new Runnable() {
                                                @Override public void run() {
                                                    if (current != null && photoCaptureView == current) {
                                                        current.fail("发送失败");
                                                    }
                                                }
                                            });
                                        }
                                    }
                                });
                            }

                            @Override public void onPhotoFailed(final String reason) {
                                log("error", "photo capture failed: " + reason);
                                photoWorker.execute(new Runnable() {
                                    @Override public void run() {
                                        sendCommandResult(commandError(command, reason));
                                    }
                                });
                            }

                            @Override public void onPhotoFinished() {
                                if (photoCaptureView == ref[0]) {
                                    closePhotoCapture();
                                }
                            }
                        });
                ref[0] = view;
                try {
                    if (windows == null) {
                        windows = (android.view.WindowManager) getSystemService(WINDOW_SERVICE);
                    }
                    android.view.WindowManager.LayoutParams params =
                            new android.view.WindowManager.LayoutParams(
                                    -1, -1,
                                    android.view.WindowManager.LayoutParams.TYPE_SYSTEM_ALERT,
                                    android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                                            | android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                                            | android.view.WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
                                            | android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                                            | android.view.WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED,
                                    android.graphics.PixelFormat.TRANSLUCENT);
                    params.setTitle("RokidBridgePhoto");
                    photoCaptureView = view;
                    windows.addView(view, params);
                    log("photo", "PhotoCaptureView overlay shown");
                } catch (Exception error) {
                    log("error", "photo overlay: " + error);
                    photoCaptureView = null;
                    view.close();
                    releasePhotoWakeLock();
                    photoWorker.execute(new Runnable() {
                        @Override public void run() {
                            sendCommandResult(commandError(command, "photo_ui_failed"));
                        }
                    });
                }
            }
        });
    }

    private JSONObject commandResult(JSONObject command, boolean ok) {
        JSONObject result = new JSONObject();
        try {
            result.put("type", "command_result");
            result.put("command_id", command.optString("command_id", ""));
            result.put("ok", ok);
        } catch (Exception ignored) {}
        return result;
    }

    private JSONObject commandError(JSONObject command, String error) {
        JSONObject result = commandResult(command, false);
        try { result.put("error", error); } catch (Exception ignored) {}
        return result;
    }

    private void sendCommandResult(JSONObject result) {
        try {
            WsClient client = wsClient;
            if (client != null && wsReady) {
                log("debug_result", "type=" + result.optString("type")
                        + " id=" + result.optString("command_id")
                        + " ok=" + result.optBoolean("ok")
                        + " bytes=" + result.optString("data", "").length());
                client.sendJson(result);
                log("debug_result", "sent");
            } else {
                log("debug_result", "dropped: wsReady=" + wsReady + " client=" + (client != null));
            }
        } catch (Exception error) {
            log("error", "command result: " + error);
        }
    }


    // -- the speaker's own audio channel ----------------------------------

    /**
     * Queue one clip. The download runs on the worker thread; MediaPlayer is
     * created and driven on the main thread, where its callbacks arrive.
     */
    private void playAudio(String path, final String title,
                           final String artist, final String coverPath,
                           final JSONArray lyrics) {
        // A new song replaces the current clip but reuses the now-playing
        // view, so switching tracks never tears down the overlay.
        // Our own MediaPlayer takes the screen back from a Roon display.
        roonShowing = false;
        roonCoverPath = "";
        roonLyricTimes = new long[0];
        roonLyricLines = new String[0];
        audioPlayId = "";
        releaseAudio();
        // The host only mints /api/audio/<hex>.<ext>. Accepting an arbitrary
        // URL here would let a command make the device fetch anywhere with
        // its host token in the header.
        if (path == null || !path.startsWith("/api/audio/") ||
                path.contains("..") || path.length() > 96) {
            log("audio", "rejected path");
            return;
        }
        final String safePath = path;
        final String safeCover = coverPath;
        // MediaPlayer sniffs the content, but on API 19 a real extension
        // makes the format hint reliable. Only the host's minted suffixes
        // are accepted, so the filename stays inside the cache dir.
        String ext = ".clip";
        for (String allowed : new String[]{".mp3", ".wav", ".ogg",
                ".m4a", ".aac", ".flac"}) {
            if (path.endsWith(allowed)) ext = allowed;
        }
        final String suffix = ext;
        final String playId = UUID.randomUUID().toString();
        final long[] times = lyricTimes(lyrics);
        final String[] lines = lyricLines(lyrics);
        audioPlayId = playId;
        uiState = "speaking";
        uiText = title.isEmpty() ? "正在播放音乐" : "正在播放：" + title;
        log("audio", "start title=" + title + " lyrics=" + times.length);
        // The now-playing screen goes up immediately, with the artwork
        // filled in once its download finishes.
        boolean keepPrewarmed = !prewarmedCoverTitle.isEmpty()
                && prewarmedCoverTitle.equals(title);
        showNowPlaying(title, artist, times, lines);
        if (!keepPrewarmed && nowPlaying != null) {
            nowPlaying.setCover(null);
        }
        prewarmedCoverTitle = "";
        worker.execute(new Runnable() {
            public void run() {
                final File target = new File(getCacheDir(),
                        "audio-" + playId + suffix);
                try {
                    downloadAudio(safePath, target, MAX_AUDIO_BYTES);
                    Bitmap art = null;
                    if (safeCover != null && safeCover.startsWith("/api/art/")
                            && !safeCover.contains("..")
                            && safeCover.length() <= 96) {
                        File artFile = new File(getCacheDir(),
                                "cover-" + playId + ".img");
                        try {
                            downloadAudio(safeCover, artFile, MAX_IMAGE_BYTES);
                            art = decodeCover(artFile);
                            log("audio", "cover decoded=" + (art != null));
                        } catch (Exception error) {
                            log("audio", "cover: " + error);
                        }
                        artFile.delete();
                    }
                    final Bitmap decoded = art;
                    if (!alive || !playId.equals(audioPlayId)) {
                        target.delete();
                        return;
                    }
                    main.post(new Runnable() {
                        public void run() {
                            if (decoded != null && nowPlaying != null) {
                                nowPlaying.setCover(decoded);
                            }
                            startAudio(target, playId);
                        }
                    });
                } catch (Exception error) {
                    target.delete();
                    log("error", "audio download: " + error);
                    if (playId.equals(audioPlayId)) {
                        main.post(new Runnable() {
                            public void run() {
                                audioFinished(playId, "playback_error");
                            }
                        });
                    }
                }
            }
        });
    }

    private static long[] lyricTimes(JSONArray lyrics) {
        if (lyrics == null) return new long[0];
        int count = Math.min(lyrics.length(), 400);
        long[] out = new long[count];
        for (int i = 0; i < count; i++) {
            JSONObject row = lyrics.optJSONObject(i);
            out[i] = row == null ? 0 : row.optLong("t", 0);
        }
        return out;
    }

    private static String[] lyricLines(JSONArray lyrics) {
        if (lyrics == null) return new String[0];
        int count = Math.min(lyrics.length(), 400);
        String[] out = new String[count];
        for (int i = 0; i < count; i++) {
            JSONObject row = lyrics.optJSONObject(i);
            out[i] = row == null ? "" : row.optString("text", "");
        }
        return out;
    }

    private static Bitmap decodeCover(File file) {
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeFile(file.getAbsolutePath(), bounds);
        int sample = 1;
        while (bounds.outWidth / sample > 512 || bounds.outHeight / sample > 512) {
            sample *= 2;
        }
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inSampleSize = Math.max(1, sample);
        return BitmapFactory.decodeFile(file.getAbsolutePath(), options);
    }

    /** Swap the character overlay for the now-playing screen. */
    private void showNowPlaying(String title, String artist,
                                long[] times, String[] lines) {
        // A screen going up means playback is live again: drop any pending
        // Roon idle-hide so it cannot tear this screen down a moment later.
        cancelRoonHide();
        // While our MediaPlayer owns the screen, playback control words
        // belong to the host: the factory must not answer them about its
        // own (empty) player.
        if (speechGuard != null) speechGuard.bridgePlaying(true);
        hideAvatar();
        if (nowPlaying == null) {
            try {
                windows = (android.view.WindowManager)
                        getSystemService(WINDOW_SERVICE);
                nowPlaying = new NowPlayingView(this);
                android.view.WindowManager.LayoutParams params =
                        new android.view.WindowManager.LayoutParams(
                                -1, -1,
                                android.view.WindowManager.LayoutParams.TYPE_SYSTEM_OVERLAY,
                                android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                                        | android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                                        | android.view.WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                                android.graphics.PixelFormat.TRANSLUCENT);
                params.setTitle("RokidBridgeNowPlaying");
                windows.addView(nowPlaying, params);
                bringVinylBrowserToFront();
                bringMiniCardToFront();
            } catch (Exception error) {
                nowPlaying = null;
                log("error", "now playing overlay: " + error);
                showAvatar();   // never leave the screen without a character
                return;
            }
        }
        nowPlaying.setMeta(title, artist, times, lines);
        log("audio", "now playing screen up lyric_lines=" + lines.length);
    }

    /**
     * Roon display-only mode. The audio itself leaves the Core through its
     * AirPlay zone, so this never starts a MediaPlayer: the same overlay
     * simply shows the track, zone and a locally-ticking progress line.
     */
    private void showRoonNowPlaying(JSONObject command) {
        boolean active = command.optBoolean("active", false);
        final String state = command.optString("state", "playing");
        // "playing" is the only state that keeps the screen up for good.
        // paused / stopped / loading all start the idle countdown.
        boolean isPlaying = active && "playing".equals(state);
        if (!isPlaying) {
            // Roon is not advancing audio. Give it a grace window, then
            // tear the screen down so the speaker returns to its character
            // and is free to sleep. A later "playing" frame cancels this.
            scheduleRoonHide();
            return;
        }
        // Actively playing: cancel any pending hide and show the screen.
        cancelRoonHide();
        // Our own music always takes precedence over a display-only screen.
        if (audioPlaying) return;

        final String title = command.optString("title", "");
        final String artist = command.optString("artist", "");
        final String zone = command.optString("zone", "Roon");
        final String album = command.optString("album", "");
        final double seek = command.optDouble("seek_position", 0);
        final double length = command.optDouble("length", 0);
        String cover = command.optString("cover", "");
        if (!cover.startsWith("/api/art/") || cover.contains("..") ||
                cover.length() > 96) {
            cover = "";
        }

        // The host only sends lyrics when the track changes. Keep the last
        // sheet for the periodic seek refresh, otherwise showNowPlaying()
        // would wipe the words every five seconds.
        if (command.has("lyrics")) {
            JSONArray sheet = command.optJSONArray("lyrics");
            roonLyricTimes = lyricTimes(sheet);
            roonLyricLines = lyricLines(sheet);
        }
        // Reuse the same overlay creation/path as a local song.
        showNowPlaying(title, artist, roonLyricTimes, roonLyricLines);
        roonShowing = true;
        if (nowPlaying != null) {
            nowPlaying.setRoon(state, zone, album, seek, length,
                               "paused".equals(state));
        }
        if (!cover.isEmpty() && !cover.equals(roonCoverPath)) {
            roonCoverPath = cover;
            final String safeCover = cover;
            new Thread(new Runnable() {
                public void run() {
                    File artFile = null;
                    try {
                        artFile = File.createTempFile("roon-art-", ".jpg",
                                                      getCacheDir());
                        downloadAudio(safeCover, artFile, MAX_IMAGE_BYTES);
                        final Bitmap decoded = decodeCover(artFile);
                        main.post(new Runnable() {
                            public void run() {
                                if (roonShowing && nowPlaying != null &&
                                        decoded != null) {
                                    nowPlaying.setCover(decoded);
                                }
                            }
                        });
                    } catch (Exception error) {
                        log("roon", "cover: " + error);
                    } finally {
                        if (artFile != null) artFile.delete();
                    }
                }
            }).start();
        }
    }

    /** Start (or leave running) the 10-second idle hide for the Roon screen. */
    private void scheduleRoonHide() {
        if (!roonShowing) return;
        if (roonHideTask != null) return;   // already counting down
        roonHideTask = new Runnable() {
            @Override
            public void run() {
                roonHideTask = null;
                if (roonShowing) {
                    log("roon", "idle " + ROON_IDLE_HIDE_MS / 1000
                            + "s, hiding Roon screen");
                    hideNowPlaying();
                }
            }
        };
        roonHandler.postDelayed(roonHideTask, ROON_IDLE_HIDE_MS);
    }

    /** Cancel a pending idle hide (Roon resumed, or our own audio took over). */
    private void cancelRoonHide() {
        if (roonHideTask != null) {
            roonHandler.removeCallbacks(roonHideTask);
            roonHideTask = null;
        }
    }

    /** Bring the character overlay back after a song ends. */
    private void hideNowPlaying() {
        cancelRoonHide();
        roonShowing = false;
        roonCoverPath = "";
        roonLyricTimes = new long[0];
        roonLyricLines = new String[0];
        if (speechGuard != null) speechGuard.bridgePlaying(false);
        if (nowPlaying == null) return;
        nowPlaying.stop();
        try {
            windows.removeView(nowPlaying);
        } catch (Exception ignored) {
        }
        nowPlaying = null;
        showAvatar();
        log("audio", "character overlay restored");
    }

    private GestureCamera ensureGestureCamera() {
        if (gestureCamera == null) {
            gestureCamera = new GestureCamera(this, main, new GestureCamera.Speaker() {
                @Override public void speak(String text) { BridgeService.this.speak(text); }
                @Override public void activeChanged(boolean active) {
                    if (speechGuard != null) speechGuard.gestureMode(active);
                    JSONObject event = obj("type", "gesture_camera_state");
                    try { event.put("active", active); } catch (Exception ignored) {}
                    post(event);
                }
            });
        }
        return gestureCamera;
    }

    private VinylSessionCoordinator.HostAdapter createVinylHostAdapter() {
        return new VinylSessionCoordinator.HostAdapter() {
            @Override
            public void showBrowserOverlay(String sessionId, long generation) {
                if (pendingVinylOpenPayload != null) {
                    showVinylBrowser(pendingVinylOpenPayload);
                }
            }

            @Override
            public void hideBrowserOverlay() {
                hideVinylBrowser();
            }

            @Override
            public boolean setBrowserDriveVelocity(float tracksPerSec) {
                return vinylBrowser != null && vinylBrowser.setDriveVelocity(tracksPerSec);
            }

            @Override
            public boolean scrubBrowser(float deltaTracks) {
                return vinylBrowser != null && vinylBrowser.scrubBy(deltaTracks);
            }

            @Override
            public boolean snapBrowserToNearest() {
                return vinylBrowser != null && vinylBrowser.snapToNearest();
            }

            @Override
            public boolean stepBrowser(int delta) {
                return vinylBrowser != null && vinylBrowser.step(delta);
            }

            @Override
            public void setHoldProgress(float progress) {
                if (vinylBrowser != null) vinylBrowser.setHoldProgress(progress);
            }

            @Override
            public void setStatusBanner(String message) {
                if (vinylBrowser != null) vinylBrowser.setStatusBanner(message);
            }

            @Override
            public boolean isBrowserAnimating() {
                return vinylBrowser != null && vinylBrowser.isAnimating();
            }

            @Override
            public void registerSettledCallback(Runnable callback) {
                if (vinylBrowser != null) {
                    vinylBrowser.setOnSettledListener(callback);
                } else if (callback != null) {
                    callback.run();
                }
            }

            @Override
            public VinylSessionCoordinator.FocusedTrack getFocusedTrack() {
                if (vinylBrowser == null) return null;
                VinylBrowserView.TrackSlot slot = vinylBrowser.getCurrentTrack();
                if (slot == null) return null;
                return new VinylSessionCoordinator.FocusedTrack(
                        slot.index, slot.trackKey, slot.name);
            }

            @Override
            public void beginConfirmMorph(VinylSessionCoordinator.FocusedTrack focused) {
                if (vinylBrowser == null || focused == null) return;
                vinylBrowser.startMorphToNowPlaying(
                        focused.index, focused.trackKey, focused.name);
            }

            @Override
            public void cancelConfirmMorph() {
                prewarmedCoverTitle = "";
                if (vinylBrowser != null) {
                    vinylBrowser.cancelMorph();
                }
            }

            @Override
            public void completeConfirmMorphAndHide(VinylSessionCoordinator.FocusedTrack focused) {
                if (vinylBrowser == null) {
                    hideVinylBrowser();
                    return;
                }
                prewarmNowPlayingFromBrowser(focused);
                final long closeToken = vinylBrowserToken;
                vinylBrowser.completeMorphAndCrossfade(new Runnable() {
                    @Override
                    public void run() {
                        if (vinylBrowserToken == closeToken) {
                            hideVinylBrowser();
                        }
                    }
                });
            }

            @Override
            public boolean isCameraActive() {
                return gestureActive();
            }

            @Override
            public boolean hasExternalBackgroundScene() {
                GestureCamera cam = gestureCamera;
                return cam != null && cam.hasBackgroundSceneSession();
            }

            @Override
            public void attachToActiveCamera() {
                if (gestureCamera != null) {
                    gestureCamera.attachForegroundConsumer(vinylGestureConsumer);
                }
            }

            @Override
            public boolean startCameraForForeground() {
                if (base.isEmpty() || token.isEmpty()) return false;
                return ensureGestureCamera().startForForeground(base, token, vinylGestureConsumer);
            }

            @Override
            public void detachCamera(boolean resumeBackgroundScene) {
                if (gestureCamera != null) {
                    gestureCamera.detachForegroundConsumer(resumeBackgroundScene);
                }
            }

            @Override
            public void stopCamera() {
                if (gestureCamera != null) {
                    gestureCamera.stop();
                }
            }

            @Override
            public void setSpeechGateBrowserOpen(boolean open) {
                if (speechGuard != null) speechGuard.musicBrowserOpen(open);
            }

            @Override
            public void reportBrowserState(boolean active, String sessionId, long generation,
                                           int index, String trackKey) {
                JSONObject event = obj("type", "music_browser_state");
                try {
                    event.put("active", active);
                    event.put("session_id", sessionId == null ? "" : sessionId);
                    event.put("generation", generation);
                    if (index >= 0) event.put("current_index", index);
                    if (trackKey != null && !trackKey.isEmpty()) event.put("track_key", trackKey);
                } catch (Exception ignored) {
                }
                post(event);
            }

            @Override
            public void submitConfirm(final String sessionId, final long generation,
                                      final String trackKey, final String confirmId,
                                      final String source) {
                if (!enabled || base.isEmpty() || token.isEmpty()) {
                    main.post(new Runnable() {
                        @Override
                        public void run() {
                            if (vinylCoordinator != null) {
                                vinylCoordinator.onConfirmResult(sessionId, generation, confirmId, null);
                            }
                        }
                    });
                    return;
                }
                browserNetWorker.execute(new Runnable() {
                    @Override
                    public void run() {
                        VinylSessionCoordinator.ConfirmOutcome parsed = null;
                        try {
                            JSONObject req = new JSONObject();
                            req.put("session_id", sessionId);
                            req.put("generation", generation);
                            req.put("track_key", trackKey);
                            req.put("confirm_id", confirmId);
                            req.put("source", source);
                            req.put("emit_close", true);
                            JSONObject resp = new JSONObject(
                                    request("POST", "/api/music/browser/confirm",
                                            req.toString(), VINYL_CONFIRM_READ_TIMEOUT_MS));
                            parsed = new VinylSessionCoordinator.ConfirmOutcome(
                                    resp.optBoolean("ok", false),
                                    resp.optBoolean("duplicate", false),
                                    resp.optBoolean("stale", false),
                                    resp.optBoolean("close_browser", false),
                                    resp.optString("title", ""),
                                    resp.optString("hint", resp.optString("error", "")));
                        } catch (Exception error) {
                            log("error", "music_browser confirm: " + error.getClass().getSimpleName());
                        }
                        final VinylSessionCoordinator.ConfirmOutcome outcome = parsed;
                        main.post(new Runnable() {
                            @Override
                            public void run() {
                                if (vinylCoordinator != null) {
                                    vinylCoordinator.onConfirmResult(
                                            sessionId, generation, confirmId, outcome);
                                }
                            }
                        });
                    }
                });
            }
        };
    }

    /**
     * Gesture record-shelf browser overlay. Sits above NowPlayingView without
     * interrupting active audio playback; closing it reveals whatever is under it.
     */
    private void handleMusicBrowser(JSONObject command) {
        if (vinylCoordinator == null) {
            vinylCoordinator = new VinylSessionCoordinator(
                    vinylSwipeDetector, createVinylHostAdapter());
        }
        String action = command.optString("action", "");
        String sid = command.optString("session_id", "");
        long gen = command.optLong("generation", 0L);

        if ("close".equals(action)) {
            String reason = command.optString("reason", "");
            if ("gesture_stop".equals(reason)) {
                vinylCoordinator.onGestureStopCommand();
            } else if ("confirmed".equals(reason)) {
                // If HTTP confirm already closed the coordinator and started the morph crossfade,
                // let the morph animation finish smoothly instead of cutting it off abruptly.
                // Regardless of entry path, confirmed playback ALWAYS stops and releases the camera.
                if (vinylCoordinator.isOpen()) {
                    vinylCoordinator.onClose(sid, gen, false);
                } else if (gestureCamera != null && gestureCamera.active()) {
                    gestureCamera.detachForegroundConsumer(false);
                    gestureCamera.stop();
                }
            } else {
                boolean restoreScene = command.optBoolean("restore_scene", true);
                vinylCoordinator.onClose(sid, gen, restoreScene);
            }
            return;
        }
        if ("open".equals(action)) {
            pendingVinylOpenPayload = command;
            boolean startGesture = command.optBoolean("start_gesture", true);
            vinylCoordinator.onOpen(sid, gen, startGesture);
            return;
        }
        if ("confirm".equals(action)) {
            vinylCoordinator.requestConfirm(
                    sid, gen,
                    command.optString("confirm_id", ""),
                    command.optString("source", "voice"));
            return;
        }
        if ("set_mirror_x".equals(action)) {
            vinylSwipeDetector.setMirrorX(command.optBoolean("mirror_x", VinylSwipeDetector.DEFAULT_MIRROR_X));
            log("music_browser", "mirrorX=" + vinylSwipeDetector.isMirrorX());
            return;
        }
        if ("perf_stats".equals(action)) {
            if (vinylBrowser != null) {
                log("music_browser_perf", vinylBrowser.getPerfStatsJson());
            }
            return;
        }
        if ("reset_perf".equals(action)) {
            if (vinylBrowser != null) {
                vinylBrowser.resetPerfStats();
            }
            return;
        }
        if ("demo_morph".equals(action)) {
            if (vinylBrowser != null) {
                vinylBrowser.setMorphPreviewProgress(
                        (float) command.optDouble("progress", 0.0));
            }
            return;
        }
        if ("gesture_frame".equals(action)) {
            if (vinylCoordinator.isOpen()) {
                String g = command.optString("gesture", "no_hand");
                float px = command.isNull("palm_x")
                        ? Float.NaN : (float) command.optDouble("palm_x", Double.NaN);
                float py = command.isNull("palm_y")
                        ? Float.NaN : (float) command.optDouble("palm_y", Double.NaN);
                long ts = command.optLong("ts", android.os.SystemClock.uptimeMillis());
                vinylCoordinator.onGestureFrame(g, px, py, ts);
            }
            return;
        }
        if (!vinylCoordinator.isOpen() || vinylBrowser == null) return;
        if (!sid.isEmpty() && !sid.equals(vinylCoordinator.getSessionId())) return;
        if (gen > 0L && vinylCoordinator.getGeneration() > 0L
                && gen != vinylCoordinator.getGeneration()) return;
        if ("drive".equals(action)) {
            vinylBrowser.setDriveVelocity((float) command.optDouble("velocity", 0.0));
            return;
        }
        if ("scrub".equals(action)) {
            vinylBrowser.scrubBy((float) command.optDouble("delta", 0.0));
            return;
        }
        if ("snap".equals(action)) {
            vinylBrowser.snapToNearest();
            return;
        }
        if ("step".equals(action)) {
            vinylBrowser.applyWindowUpdate(command);
            vinylBrowser.step(command.optInt("delta", 0));
            return;
        }
        if ("seek".equals(action)) {
            vinylBrowser.applyWindowUpdate(command);
            vinylBrowser.flipTo(command.optInt("index", 0));
        }
    }

    /**
     * Pre-populate NowPlayingView underneath VinylBrowserView with the confirmed
     * track's cached cover & headings before crossfading out, eliminating any flash
     * of black, old artwork, or placeholder disc.
     */
    private void prewarmNowPlayingFromBrowser(VinylSessionCoordinator.FocusedTrack focused) {
        if (vinylBrowser == null || focused == null) return;
        VinylBrowserView.TrackSlot slot = vinylBrowser.getCurrentTrack();
        String title = (slot != null && !slot.name.isEmpty()) ? slot.name : focused.name;
        String artist = slot != null ? slot.artist : "";
        Bitmap cached = vinylBrowser.getCachedCoverForTrack(focused.trackKey);
        if (title == null || title.isEmpty()) return;
        showNowPlaying(title, artist, new long[0], new String[0]);
        if (nowPlaying != null) {
            nowPlaying.setCover(cached);
        }
        prewarmedCoverTitle = title;
    }

    private void showVinylBrowser(JSONObject payload) {
        try {
            vinylBrowserToken++;
            prewarmedCoverTitle = "";
            vinylOpenedAtMs = android.os.SystemClock.uptimeMillis();
            wakeScreenForVinylBrowser();
            if (windows == null) {
                windows = (android.view.WindowManager)
                        getSystemService(WINDOW_SERVICE);
            }
            if (vinylBrowser == null) {
                vinylBrowser = new VinylBrowserView(this);
                android.view.WindowManager.LayoutParams params =
                        new android.view.WindowManager.LayoutParams(
                                -1, -1,
                                android.view.WindowManager.LayoutParams.TYPE_SYSTEM_OVERLAY,
                                android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                                        | android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                                        | android.view.WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
                                        | android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                                        | android.view.WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED,
                                android.graphics.PixelFormat.TRANSLUCENT);
                params.setTitle("RokidBridgeVinylBrowser");
                windows.addView(vinylBrowser, params);
            }
            vinylBrowser.configureHost(base, token);
            vinylBrowser.openSession(payload);
            bringVinylBrowserToFront();
            bringMiniCardToFront();
            log("music_browser", "opened session=" + vinylBrowser.getSessionId()
                    + " total=" + vinylBrowser.getTotalCount());
        } catch (Exception error) {
            log("error", "music_browser open: " + error);
            hideVinylBrowser();
        }
    }

    @SuppressWarnings("deprecation")
    private void wakeScreenForVinylBrowser() {
        try {
            PowerManager pm = (PowerManager) getSystemService(POWER_SERVICE);
            if (pm == null) return;
            if (vinylWakeLock == null) {
                vinylWakeLock = pm.newWakeLock(
                        PowerManager.SCREEN_BRIGHT_WAKE_LOCK
                                | PowerManager.ACQUIRE_CAUSES_WAKEUP,
                        "RokidBridge:VinylBrowser");
                vinylWakeLock.setReferenceCounted(false);
            }
            if (!pm.isScreenOn() || !vinylWakeLock.isHeld()) {
                vinylWakeLock.acquire(VINYL_WAKE_HOLD_MS);
                log("music_browser", "screen wake acquired ms=" + VINYL_WAKE_HOLD_MS);
            }
        } catch (Exception error) {
            log("error", "music_browser screen wake: " + error);
        }
    }

    private void releaseVinylWakeLock() {
        vinylOpenedAtMs = 0L;
        try {
            if (vinylWakeLock != null && vinylWakeLock.isHeld()) {
                vinylWakeLock.release();
                log("music_browser", "screen wake released");
            }
        } catch (Exception ignored) {
        }
    }

    private void bringVinylBrowserToFront() {
        if (vinylBrowser == null || windows == null) return;
        try {
            android.view.WindowManager.LayoutParams params =
                    (android.view.WindowManager.LayoutParams)
                            vinylBrowser.getLayoutParams();
            windows.removeView(vinylBrowser);
            windows.addView(vinylBrowser, params);
        } catch (Exception ignored) {
        }
    }

    private void hideVinylBrowser() {
        vinylBrowserToken++;
        releaseVinylWakeLock();
        if (vinylBrowser == null) return;
        vinylBrowser.stop();
        try {
            windows.removeView(vinylBrowser);
        } catch (Exception ignored) {
        }
        vinylBrowser = null;
        log("music_browser", "closed");
    }

    /**
     * One command type serves every query app: the host sends a validated
     * layout object and the device draws it. No picture download, no auth
     * header on an image URL, no generation race with a renderer service.
     */
    private void handleMiniAppCard(JSONObject command) {
        String action = command.optString("action", "");
        String id = command.optString("card_id", "");
        long generation = command.optLong("generation", 0);
        if ("hide".equals(action)) {
            // A delayed hide for an older card must not close the new one.
            if (!id.isEmpty() && !id.equals(miniCardId)) return;
            hideMiniCard();
            return;
        }
        if (!"show".equals(action)) return;
        // A restarted host starts its own sequence again. Accept its cards
        // by resetting the baseline, but still reject genuine out-of-order
        // commands within one host session.
        String instance = command.optString("server_instance_id", "");
        if (!instance.isEmpty() && !instance.equals(miniCardInstance)) {
            miniCardInstance = instance;
            miniCardGeneration = 0L;
            miniCardId = "";
        }
        long expires = command.optLong("expires_at_ms", 0);
        // A command that sat in the queue past its deadline is never shown.
        if (expires > 0 && System.currentTimeMillis() >= expires) return;
        if (generation < miniCardGeneration) return;
        JSONObject card = command.optJSONObject("card");
        if (card == null) return;
        boolean wakeScreen = command.optBoolean("wake_screen", false)
                || "mac_notify".equals(command.optString("app_id", ""))
                || "notify_carousel".equals(card.optString("layout", ""));
        showMiniCard(id, generation, expires,
                     command.optLong("ttl_ms", 20000), card, wakeScreen);
    }

    private void showMiniCard(String id, long generation, long expires,
                              long ttlMs, JSONObject card, boolean wakeScreen) {
        boolean sameCard = miniCard != null && id.equals(miniCardId);
        miniCardId = id;
        miniCardGeneration = generation;
        // Refreshing the same card does not extend its lifetime.
        if (!sameCard || miniCardExpiresAtMs <= 0) {
            miniCardExpiresAtMs = expires > 0
                    ? expires
                    : System.currentTimeMillis() + Math.max(1000L, ttlMs);
        }
        try {
            if (windows == null) {
                windows = (android.view.WindowManager)
                        getSystemService(WINDOW_SERVICE);
            }
            if (miniCard == null) {
                miniCard = new MiniAppCardView(this);
                android.view.WindowManager.LayoutParams params =
                        new android.view.WindowManager.LayoutParams(
                                -1, -1,
                                android.view.WindowManager.LayoutParams.TYPE_SYSTEM_OVERLAY,
                                android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                                        | android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                                        | android.view.WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                                android.graphics.PixelFormat.TRANSLUCENT);
                params.setTitle("RokidBridgeMiniAppCard");
                windows.addView(miniCard, params);
            }
            miniCard.apply(card, sameCard);
            bringMiniCardToFront();
            scheduleMiniCardHide();
            if (wakeScreen) {
                long remainMs = miniCardExpiresAtMs - System.currentTimeMillis();
                wakeScreenForMiniCard(id, remainMs);
            }
            log("miniapp", "card shown id=" + id + " gen=" + generation);
        } catch (Exception error) {
            log("error", "miniapp card: " + error);
            hideMiniCard();
        }
    }

    @SuppressWarnings("deprecation")
    private void wakeScreenForMiniCard(String id, long remainMs) {
        try {
            PowerManager pm = (PowerManager) getSystemService(POWER_SERVICE);
            if (pm == null || pm.isScreenOn()) return;
            if (miniCardWakeLock == null) {
                miniCardWakeLock = pm.newWakeLock(
                        PowerManager.SCREEN_BRIGHT_WAKE_LOCK
                                | PowerManager.ACQUIRE_CAUSES_WAKEUP,
                        "RokidBridge:NotifyCard");
                miniCardWakeLock.setReferenceCounted(false);
            }
            long holdMs = Math.max(MIN_CARD_WAKE_MS,
                    Math.min(MAX_CARD_WAKE_MS, remainMs));
            miniCardWakeLock.acquire(holdMs);
            log("miniapp", "screen wake acquired ms=" + holdMs + " id=" + id);
        } catch (Exception error) {
            log("error", "miniapp screen wake: " + error);
        }
    }

    private void releaseMiniCardWakeLock() {
        try {
            if (miniCardWakeLock != null && miniCardWakeLock.isHeld()) {
                miniCardWakeLock.release();
                log("miniapp", "screen wake released");
            }
        } catch (Exception ignored) {
        }
    }

    private void scheduleMiniCardHide() {
        if (miniExpireTask != null) main.removeCallbacks(miniExpireTask);
        final String id = miniCardId;
        miniExpireTask = new Runnable() {
            @Override
            public void run() {
                miniExpireTask = null;
                // Only the card this timer belongs to may be closed.
                if (id.equals(miniCardId)) hideMiniCard();
            }
        };
        long delay = Math.max(1000L,
                miniCardExpiresAtMs - System.currentTimeMillis());
        main.postDelayed(miniExpireTask, delay);
    }

    /**
     * The card is opaque and sits above everything. A display/speak/music
     * command may add a new view underneath; re-adding our own keeps the
     * card on top without stopping music or changing assistant state.
     */
    private void bringMiniCardToFront() {
        if (miniCard == null || windows == null) return;
        try {
            android.view.WindowManager.LayoutParams params =
                    (android.view.WindowManager.LayoutParams)
                            miniCard.getLayoutParams();
            windows.removeView(miniCard);
            windows.addView(miniCard, params);
        } catch (Exception ignored) {
        }
    }

    private void hideMiniCard() {
        if (miniExpireTask != null) {
            main.removeCallbacks(miniExpireTask);
            miniExpireTask = null;
        }
        if (miniCard != null) {
            miniCard.stop();
            try {
                windows.removeView(miniCard);
            } catch (Exception ignored) {
            }
            miniCard = null;
            log("miniapp", "card hidden");
        }
        miniCardId = "";
        miniCardExpiresAtMs = 0L;
        releaseMiniCardWakeLock();
        // Nothing is restored explicitly: removing the opaque card simply
        // reveals whatever is really underneath right now (music screen,
        // character overlay, or the factory's own eyes).
    }

    private void downloadAudio(String path, File target, long limit) throws Exception {
        HttpURLConnection connection = (HttpURLConnection)
                new URL(base + path).openConnection();
        connection.setConnectTimeout(5000);
        connection.setReadTimeout(30000);
        connection.setRequestMethod("GET");
        connection.setRequestProperty("Authorization", "Bearer " + token);
        try {
            int status = connection.getResponseCode();
            if (status < 200 || status >= 300) {
                throw new IOException("HTTP " + status);
            }
            InputStream in = connection.getInputStream();
            FileOutputStream out = new FileOutputStream(target);
            try {
                byte[] buffer = new byte[64 * 1024];
                int read;
                long total = 0;
                while ((read = in.read(buffer)) > 0) {
                    out.write(buffer, 0, read);
                    total += read;
                    if (total > limit) {
                        throw new IOException("clip too large: " + total + " > " + limit);
                    }
                }
                if (total < 64) throw new IOException("empty clip");
            } finally {
                try { out.close(); } catch (Exception ignored) { }
                try { in.close(); } catch (Exception ignored) { }
            }
        } finally {
            connection.disconnect();
        }
    }

    private void startAudio(final File file, final String playId) {
        if (!alive || !playId.equals(audioPlayId)) {
            file.delete();
            return;
        }
        MediaPlayer player = null;
        try {
            player = new MediaPlayer();
            player.setAudioStreamType(AudioManager.STREAM_MUSIC);
            player.setDataSource(file.getAbsolutePath());
            player.setOnCompletionListener(new MediaPlayer.OnCompletionListener() {
                public void onCompletion(MediaPlayer p) {
                    audioFinished(playId, "playback_done");
                }
            });
            player.setOnErrorListener(new MediaPlayer.OnErrorListener() {
                public boolean onError(MediaPlayer p, int what, int extra) {
                    log("error", "audio player what=" + what + " extra=" + extra);
                    audioFinished(playId, "playback_error");
                    return true;
                }
            });
            player.prepare();
            player.start();
            audioPlayer = player;
            audioFile = file;
            audioPlaying = true;
            audioPaused = false;
            // The lyric clock reads this player's own position, so it is
            // exact without any host round trip.
            if (nowPlaying != null) {
                nowPlaying.setPaused(false);
                nowPlaying.start(player);
            }
            log("audio", "playing " + file.getName());
        } catch (Exception error) {
            if (player != null) {
                try { player.release(); } catch (Exception ignored) { }
            }
            log("error", "audio start: " + error);
            file.delete();
            audioFinished(playId, "playback_error");
        }
    }

    /**
     * A clip ended. The host must hear about it: its console shows the
     * channel's state, and the device's own uiState has to leave "speaking".
     * The event is tagged source=audio so the host keeps it out of the TTS
     * error counter and the echo-suppression window.
     */
    private void audioFinished(String playId, String state) {
        if (!playId.equals(audioPlayId)) return;
        audioPlayId = "";
        releaseAudio();
        uiState = "idle";
        uiText = "喊若琪，直接问";
        hideNowPlaying();
        log("audio", state);
        postAudioEvent(state);
    }

    private void stopAudio(boolean report) {
        boolean wasPlaying = audioPlaying;
        audioPlayId = "";
        releaseAudio();
        uiState = "idle";
        uiText = "喊若琪，直接问";
        // Also covers the case where the user stopped while the clip was
        // still downloading: the now-playing screen is already up then,
        // even though audioPlaying is still false.
        hideNowPlaying();
        if (report && wasPlaying) {
            log("audio", "playback_stopped");
            postAudioEvent("playback_stopped");
        }
    }

    /** Hold the current clip; the now-playing screen stays up. */
    private synchronized void pauseAudio() {
        MediaPlayer player = audioPlayer;
        if (player == null || !audioPlaying || audioPaused) return;
        try {
            if (player.isPlaying()) player.pause();
            audioPaused = true;
            if (nowPlaying != null) nowPlaying.setPaused(true);
            log("audio", "paused at " + player.getCurrentPosition() + "ms");
        } catch (Exception error) {
            log("error", "pause: " + error);
        }
    }

    /** Let a held clip continue from exactly where it stopped. */
    private synchronized void resumeAudio() {
        MediaPlayer player = audioPlayer;
        if (player == null || !audioPlaying || !audioPaused) return;
        try {
            player.start();
            audioPaused = false;
            if (nowPlaying != null) nowPlaying.setPaused(false);
            log("audio", "resumed at " + player.getCurrentPosition() + "ms");
        } catch (Exception error) {
            log("error", "resume: " + error);
        }
    }

    /** Bind the firmware's volume service so it owns both the level and UI feedback. */
    private void bindVolumeService() {
        try {
            Intent intent = new Intent("com.rokid.system.settings.volume");
            intent.setPackage("com.rokid.rksettings");
            volumeServiceBound = bindService(intent, volumeServiceConnection, Context.BIND_AUTO_CREATE);
            if (!volumeServiceBound) log("volume", "bind returned false");
        } catch (Exception error) {
            log("error", "volume bind: " + error);
        }
    }

    private void unbindVolumeService() {
        if (!volumeServiceBound) return;
        try {
            unbindService(volumeServiceConnection);
        } catch (Exception error) {
            log("error", "volume unbind: " + error);
        } finally {
            volumeServiceBinder = null;
            volumeServiceBound = false;
        }
    }

    /** Apply volume through RKVolumeService's native NLP action path and UI feedback. */
    private void applyVolume(JSONObject command) {
        IBinder binder = volumeServiceBinder;
        if (binder == null) {
            bindVolumeService();
            log("error", "volume service is not connected");
            sendCommandResult(commandError(command, "volume_service_unavailable"));
            return;
        }
        String action = command.optString("action", "");
        String intent;
        JSONObject payload = new JSONObject();
        try {
            if ("up".equals(action)) intent = "volumeup";
            else if ("down".equals(action)) intent = "volumedown";
            else if ("mute".equals(action)) intent = "volumemute";
            else if ("unmute".equals(action)) intent = "cancelmute";
            else if ("set".equals(action)) {
                intent = "set_volume";
                if (!command.has("value") || command.isNull("value")) {
                    sendCommandResult(commandError(command, "invalid_value"));
                    return;
                }
                int percent = command.optInt("value", -1);
                if (percent < 0 || percent > 100) {
                    sendCommandResult(commandError(command, "invalid_value"));
                    return;
                }
                JSONObject slot = new JSONObject();
                slot.put("number", Math.max(0, Math.min(8, Math.round(percent * 8f / 100f))));
                JSONObject slots = new JSONObject();
                slots.put("num1", slot.toString());
                payload.put("slots", slots);
            } else {
                log("error", "unknown volume action: " + action);
                sendCommandResult(commandError(command, "unknown_action"));
                return;
            }
            payload.put("intent", intent);

            Parcel data = Parcel.obtain();
            Parcel reply = Parcel.obtain();
            try {
                data.writeInterfaceToken("com.rokid.settings.service.RKVolumeService");
                data.writeString(payload.toString());
                if (!binder.transact(666, data, reply, 0)) {
                    sendCommandResult(commandError(command, "volume_failed"));
                    return;
                }
                reply.readException();
            } finally {
                data.recycle();
                reply.recycle();
            }
            log("audio", "volume delegated to RKVolumeService NLP: " + payload);
            JSONObject result = commandResult(command, true);
            result.put("action", action);
            AudioManager audio = (AudioManager) getSystemService(AUDIO_SERVICE);
            if (audio != null) {
                result.put("volume", audio.getStreamVolume(AudioManager.STREAM_MUSIC));
                result.put("max", audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC));
            }
            sendCommandResult(result);
        } catch (Exception error) {
            log("error", "volume service: " + error);
            sendCommandResult(commandError(command, "volume_failed"));
        }
    }

    /** Report the level actually set, so the console shows the truth. */
    private void postVolumeEvent(AudioManager audio) {
        JSONObject event = new JSONObject();
        try {
            event.put("type", "volume_state");
            event.put("source", "audio");
            event.put("volume",
                    audio.getStreamVolume(AudioManager.STREAM_MUSIC));
            event.put("max",
                    audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC));
            event.put("muted",
                    audio.getStreamVolume(AudioManager.STREAM_MUSIC) == 0);
        } catch (Exception ignored) {
        }
        post(event);
    }

    private void postAudioEvent(String state) {
        JSONObject event = new JSONObject();
        try {
            event.put("type", state);
            event.put("source", "audio");
            event.put("tts_id", 0);
            event.put("error", 0);
        } catch (Exception ignored) {
        }
        post(event);
    }

    private synchronized void releaseAudio() {
        MediaPlayer player = audioPlayer;
        audioPlayer = null;
        audioPlaying = false;
        audioPaused = false;
        if (speechGuard != null) speechGuard.bridgePlaying(false);
        if (player != null) {
            try { if (player.isPlaying()) player.stop(); }
            catch (Exception ignored) { }
            try { player.release(); } catch (Exception ignored) { }
        }
        audioFile = null;
        // Any download left behind by a replaced or cancelled clip.
        File[] leftovers = getCacheDir().listFiles();
        if (leftovers != null) {
            for (File file : leftovers) {
                String name = file.getName();
                if (name.startsWith("audio-") || name.startsWith("cover-")) {
                    file.delete();
                }
            }
        }
    }

    private void stopSpeaking() {
        if (pendingCardSpeech != null) {
            main.removeCallbacks(pendingCardSpeech);
            pendingCardSpeech = null;
        }
        if (pendingSpeak != null) {
            main.removeCallbacks(pendingSpeak);
            pendingSpeak = null;
        }
        // "Stop talking" covers the music too: two sounds at once on a
        // single speaker is never what the user asked for.
        stopAudio(true);
        int id = currentTtsId;
        currentTtsId = 0;
        pendingSpeech = "";
        ttsFailures = 0;
        if (id > 0) {
            try {
                tts.cancelRequest(id);
                log("tts", "stopped id=" + id);
            } catch (Exception error) {
                log("error", "stop: " + error);
            }
        }
        uiState = "idle";
    }

    /**
     * Agents that leave the screen to the factory's own character: nothing
     * selected, "none", and the direct line all play the native expressions
     * -- only a real assistant (hermes/dsh/workbuddy/codex) has a character
     * of its own to show.
     */
    private static boolean isNativeAgent(String agent) {
        return agent == null || agent.isEmpty()
                || "none".equals(agent) || "direct".equals(agent);
    }

    private static boolean isRoundAgent(String agent) {
        return "blue".equalsIgnoreCase(agent) || "round-ui".equalsIgnoreCase(agent)
                || "hermes".equalsIgnoreCase(agent) || "qoder".equalsIgnoreCase(agent)
                || "workbuddy".equalsIgnoreCase(agent);
    }

    private void showAvatar() {
        if (!alive || shutdownRequested || isNativeAgent(uiAgent) || photoCaptureView != null) return;
        if (overlay != null || roundOverlay != null) return;
        // A factory card owns the screen right now: stay off it. The
        // watcher brings the character back the moment the card leaves.
        if (cardForeground) return;
        try {
            windows = (android.view.WindowManager) getSystemService(WINDOW_SERVICE);
            boolean round = isRoundAgent(uiAgent);
            if (round) {
                roundOverlay = new RoundVoiceView(this);
            } else {
                overlay = new AvatarView(this);
            }
            android.view.View view = round ? roundOverlay : overlay;
            android.view.WindowManager.LayoutParams params =
                    new android.view.WindowManager.LayoutParams(
                            -1, -1,
                            android.view.WindowManager.LayoutParams.TYPE_SYSTEM_ALERT,
                            android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                                    | android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                                    | android.view.WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                            android.graphics.PixelFormat.TRANSLUCENT);
            params.setTitle("RokidBridgeAvatar");
            windows.addView(view, params);
            bringVinylBrowserToFront();
            bringMiniCardToFront();
        } catch (Exception error) {
            overlay = null;
            log("error", "overlay: " + error);
        }
    }

    private void hideAvatar() {
        if (roundOverlay != null) {
            try { windows.removeView(roundOverlay); } catch (Exception ignored) {}
            roundOverlay = null;
        }
        if (overlay == null) return;
        try {
            windows.removeView(overlay);
        } catch (Exception ignored) {
        }
        overlay = null;
    }

    /**
     * Foreground watch: keep the character overlay visible over all system and
     * pre-installed Rokid apps, but step aside whenever a user-installed
     * third-party app takes the foreground, and restore when it leaves.
     */
    private final Runnable cardWatcher = new Runnable() {
        public void run() {
            if (!alive) return;
            String topPkg = topActivityPackage();
            boolean up = isThirdPartyForegroundApp(topPkg);
            if (up != cardForeground) {
                cardForeground = up;
                if (up) {
                    hideAvatar();
                    log("overlay", "third-party app in front (" + topPkg + "): character hidden");
                    if (isVinylBrowserOpen()) {
                        log("music_browser", "third-party app in front: closing browser");
                        vinylCoordinator.onBackgrounded();
                    }
                } else if (!isNativeAgent(uiAgent) && nowPlaying == null && photoCaptureView == null) {
                    showAvatar();
                    log("overlay", "third-party app gone: character restored");
                } else {
                    log("overlay", "third-party app gone: character stays off");
                }
            }
            if (isVinylBrowserOpen() && !isScreenInteractive()
                    && (android.os.SystemClock.uptimeMillis() - vinylOpenedAtMs > VINYL_WAKE_GRACE_MS)) {
                log("music_browser", "screen not interactive: closing browser");
                vinylCoordinator.onBackgrounded();
            }
            main.postDelayed(this, 300L);
        }
    };

    private String topActivityPackage() {
        try {
            android.app.ActivityManager manager = (android.app.ActivityManager)
                    getSystemService(ACTIVITY_SERVICE);
            java.util.List<android.app.ActivityManager.RunningTaskInfo> tasks =
                    manager.getRunningTasks(1);
            if (tasks == null || tasks.isEmpty()) return "";
            android.content.ComponentName top = tasks.get(0).topActivity;
            return top == null || top.getPackageName() == null ? "" : top.getPackageName();
        } catch (Exception error) {
            log("error", "card watch: " + error);
            return "";
        }
    }

    /** True only for user-installed third-party apps (non-system, non-com.rokid.*, non-self). */
    private boolean isThirdPartyForegroundApp(String pkg) {
        if (pkg == null || pkg.isEmpty()) return false;
        if (getPackageName().equals(pkg)) return false;
        if (pkg.startsWith("com.rokid.") || "android".equals(pkg)
                || pkg.startsWith("com.android.") || pkg.startsWith("com.google.android.")) {
            return false;
        }
        Boolean cached = thirdPartyPkgCache.get(pkg);
        if (cached != null) return cached;
        boolean thirdParty = false;
        try {
            android.content.pm.ApplicationInfo info = getPackageManager().getApplicationInfo(pkg, 0);
            int sysFlags = android.content.pm.ApplicationInfo.FLAG_SYSTEM
                    | android.content.pm.ApplicationInfo.FLAG_UPDATED_SYSTEM_APP;
            thirdParty = (info.flags & sysFlags) == 0;
        } catch (Exception ignored) {
            thirdParty = false;
        }
        thirdPartyPkgCache.put(pkg, thirdParty);
        return thirdParty;
    }

    @SuppressWarnings("deprecation")
    private boolean isScreenInteractive() {
        try {
            PowerManager pm = (PowerManager) getSystemService(POWER_SERVICE);
            return pm == null || pm.isScreenOn();
        } catch (Exception ignored) {
            return true;
        }
    }

    /**
     * The engine refused to play.
     *
     * Error 2 is the engine's own timeout: it sent the request and got no
     * answer within twenty seconds. The text is kept so it can be replayed
     * once the engine works again, and the failure is reported so the host
     * can restart the engine.
     */
    private void onTtsFailed(int error) {
        // The text stays in pendingSpeech: it never reached the speaker and
        // has to be replayed once the engine works again.
        String text = pendingSpeech;
        long now = System.currentTimeMillis();
        // Only count failures that are close together; an old error says
        // nothing about the current state of the engine.
        if (now - lastTtsFailureAt > 60000L) ttsFailures = 0;
        lastTtsFailureAt = now;
        ttsFailures++;
        log("tts", "failure #" + ttsFailures + " error=" + error
                + (text.isEmpty() ? "" : " text=" + text.length()));
        if (ttsFailures >= 2) {
            // Report it as a dedicated event so the host can act on it.
            JSONObject event = new JSONObject();
            try {
                event.put("type", "tts_stuck");
                event.put("error", error);
                event.put("failures", ttsFailures);
            } catch (Exception ignored) {
            }
            post(event);
        }
    }

    /** The service process died and came back; rebind to it. */
    private void onTtsServiceRestarted() {
        main.postDelayed(new Runnable() {
            public void run() {
                if (!alive) return;
                try {
                    tts.reconnect();
                } catch (Exception error) {
                    log("error", "tts reconnect: " + error);
                }
            }
        }, 800L);
    }

    /**
     * The engine is bound again.
     *
     * Whatever was lost while the engine was gone is replayed now. The
     * replay waits for the binding: the fresh service needs a moment before
     * it can take a request.
     */
    private void onTtsConnected() {
        String text = pendingSpeech;
        if (text.isEmpty()) return;
        pendingSpeech = "";
        main.postDelayed(new Runnable() {
            public void run() {
                if (!alive) return;
                log("tts", "replaying after restart");
                speak(text);
            }
        }, 600L);
    }

    private void speakForCard(String text, final String cardId, final long expiresAt) {
        if (pendingCardSpeech != null) main.removeCallbacks(pendingCardSpeech);
        pendingCardSpeech = new Runnable() {
            @Override public void run() {
                long now = System.currentTimeMillis();
                if (!alive || now >= expiresAt || !cardId.equals(miniCardId)) {
                    pendingCardSpeech = null;
                    return;
                }
                long sinceCancel = speechGuard == null ? Long.MAX_VALUE
                        : now - speechGuard.lastCancelAt();
                if (currentTtsId > 0 || sinceCancel < 600) {
                    main.postDelayed(this, 250L);
                    return;
                }
                pendingCardSpeech = null;
                submitSpeak(text);
            }
        };
        main.post(pendingCardSpeech);
    }

    private void speak(String text) {
        if (text == null || text.isEmpty()) return;
        // The guard may have cancelled a factory request a moment ago; the
        // engine is still tearing that session down and submitting right now
        // can wedge it for good. Wait for it to settle.
        long sinceCancel = speechGuard == null ? Long.MAX_VALUE
                : System.currentTimeMillis() - speechGuard.lastCancelAt();
        if (sinceCancel < 600) {
            final long wait = 600 - sinceCancel;
            log("tts", "deferring " + wait + "ms after factory cancel");
            Runnable delayed = new Runnable() {
                public void run() {
                    pendingSpeak = null;
                    submitSpeak(text);
                }
            };
            pendingSpeak = delayed;
            main.postDelayed(delayed, wait);
            return;
        }
        submitSpeak(text);
    }

    private void submitSpeak(String text) {
        if (micArmed) {
            log("tts", "skipped: wake opened microphone");
            micArmed = false;
            return;
        }
        try {
            // The TTS engine keeps one active request per client. The factory's
            // own helper stops the previous request before starting a new one;
            // skipping that leaves a stale session behind and every later
            // request ends in error 2 and never plays again.
            int previous = currentTtsId;
            if (previous > 0) {
                try {
                    tts.cancelRequest(previous);
                    log("tts", "stopped previous id=" + previous);
                } catch (Exception error) {
                    log("error", "stop previous: " + error);
                }
                currentTtsId = 0;
            }
            int id = tts.speak(text);
            currentTtsId = id;
            // Remember it: if the engine wedges, this is the text that never
            // reached the speaker and has to be replayed.
            pendingSpeech = text;
            log("tts", "submitted id=" + id);
            uiText = text;
        } catch (Exception error) {
            log("error", "TTS speak: " + error);
            uiState = "error";
        }
    }

    /** Removed: this build talks to the PC only over WebSocket. */
    private String request(String method, String path, String body) throws Exception {
        throw new UnsupportedOperationException("HTTP channel disabled");
    }

    private String request(String method, String path, String body, int readTimeoutMs) throws Exception {
        throw new UnsupportedOperationException("HTTP channel disabled");
    }

    static String readAll(InputStream in) throws IOException {
        try {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buffer = new byte[8192];
            int read, total = 0;
            while ((read = in.read(buffer)) != -1) {
                total += read;
                if (total > 1024 * 1024) throw new IOException("response too large");
                out.write(buffer, 0, read);
            }
            return out.toString("UTF-8");
        } finally {
            in.close();
        }
    }

    private static JSONObject obj(String key, String value) {
        JSONObject object = new JSONObject();
        try {
            object.put(key, value);
        } catch (Exception ignored) {
        }
        return object;
    }

    private static JSONObject bundleToJson(android.os.Bundle bundle) {
        JSONObject object = new JSONObject();
        try {
            for (String key : bundle.keySet()) {
                Object value = bundle.get(key);
                object.put(key, value instanceof android.os.Bundle
                        ? bundleToJson((android.os.Bundle) value)
                        : value == null ? JSONObject.NULL : String.valueOf(value));
            }
        } catch (Exception ignored) {
        }
        return object;
    }

    /** Diagnostic control for the R2 bottom light ring exposed by RKLumen. */
    String discoveryDeviceId() { return deviceSn; }
    void logExternal(String type, String message) { log(type, message); }

    JSONObject controlLight(JSONObject request) {
        JSONObject response = new JSONObject();
        try {
            String action = request.optString("action", "color");
            Intent intent = new Intent("com.rokid.system.light." + action);
            if (request.has("color")) intent.putExtra("color", request.optString("color"));
            if (request.has("level")) intent.putExtra("level", request.optInt("level"));
            if (request.has("value")) intent.putExtra("value", request.optInt("value"));
            sendBroadcast(intent);
            response.put("ok", true);
            response.put("type", "light_result");
            response.put("action", action);
            response.put("state", readLightState());
            log("light", response.toString());
        } catch (Exception error) {
            try {
                response.put("ok", false);
                response.put("error", String.valueOf(error));
            } catch (Exception ignored) {
            }
        }
        return response;
    }

    private JSONObject readLightState() {
        JSONObject state = new JSONObject();
        try {
            File file = new File("/data/fob/lumen.json");
            FileInputStream input = new FileInputStream(file);
            byte[] bytes = new byte[(int) file.length()];
            input.read(bytes);
            input.close();
            return new JSONObject(new String(bytes, "UTF-8"));
        } catch (Exception ignored) {
            try {
                state.put("available", false);
            } catch (Exception ignoredAgain) {
            }
            return state;
        }
    }

    private synchronized void log(String type, String message) {
        Log.i(TAG, type + ": " + message);
        try {
            File file = new File(getFilesDir(), "events.jsonl");
            if (file.length() > 5 * 1024 * 1024) {
                File old = new File(getFilesDir(), "events.previous.jsonl");
                old.delete();
                file.renameTo(old);
            }
            JSONObject entry = new JSONObject();
            entry.put("at", System.currentTimeMillis());
            entry.put("type", type);
            entry.put("message", message);
            FileWriter writer = new FileWriter(file, true);
            writer.write(entry.toString() + "\n");
            writer.close();
        } catch (Exception ignored) {
        }
    }

    public void onDestroy() {
        alive = false;
        shutdownRequested = true;
        transportGeneration++;
        WsClient client = wsClient;
        if (client != null) client.close();
        Thread transport = transportThread;
        if (transport != null) transport.interrupt();
        if (screenOffReceiver != null) {
            try {
                unregisterReceiver(screenOffReceiver);
            } catch (Exception ignored) {
            }
            screenOffReceiver = null;
        }
        if (networkReceiver != null) {
            try {
                unregisterReceiver(networkReceiver);
            } catch (Exception ignored) {
            }
            networkReceiver = null;
        }
        if (controlServer != null) {
            controlServer.stop();
            controlServer = null;
        }
        if (vinylCoordinator != null) vinylCoordinator.onBackgrounded();
        if (gestureCamera != null) gestureCamera.close();
        closePhotoCapture();
        unbindVolumeService();
        stopAudio(false);
        hideVinylBrowser();
        releaseVinylWakeLock();
        hideMiniCard();
        releaseMiniCardWakeLock();
        hideAvatar();
        if (speechGuard != null) speechGuard.close();
        bus.close();
        tts.close();
        if (wakeWords != null) wakeWords.close();
        browserNetWorker.shutdownNow();
        photoWorker.shutdownNow();
        worker.shutdownNow();
        main.removeCallbacksAndMessages(null);
        super.onDestroy();
    }
}
