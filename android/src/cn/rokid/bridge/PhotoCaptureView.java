package cn.rokid.bridge;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Matrix;
import android.graphics.Path;
import android.graphics.SurfaceTexture;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.view.Gravity;
import android.view.TextureView;
import android.widget.FrameLayout;
import android.hardware.Camera;
import android.media.AudioManager;
import android.media.MediaPlayer;
import android.util.Log;
import android.media.ToneGenerator;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;

/** 明确请求拍照时临时显示的 320dp 圆形投影界面。 */
@SuppressWarnings("deprecation")
final class PhotoCaptureView extends FrameLayout implements TextureView.SurfaceTextureListener {
    interface Host {
        void onPhotoCaptured(byte[] jpeg);
        void onPhotoFailed(String reason);
        void onPhotoFinished();
    }

    private static final int TEAL = Color.rgb(152, 238, 232);
    private static final int AMBER = Color.rgb(255, 179, 107);
    private static final int WHITE = Color.rgb(247, 255, 254);
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Host host;
    private Camera camera;
    private final TextureView preview;
    private final Path mask = new Path();
    private boolean autofocus, firstFrame;
    private MediaPlayer shutterSound;
    private ToneGenerator tone;
    private Runnable countdown;
    private Runnable cameraTimeout;
    private int count = 3;
    private String state = "prepare";
    private long stateAt;
    private boolean closed;

    private final int pictureWidth, pictureHeight;
    private int selectedWidth, selectedHeight;

    int photoWidth() { return selectedWidth; }
    int photoHeight() { return selectedHeight; }

    PhotoCaptureView(Context context, int width, int height, Host host) {
        super(context);
        this.host = host;
        pictureWidth = width;
        pictureHeight = height;
        preview = new TextureView(context);
        int side = Math.round(320f * getResources().getDisplayMetrics().density);
        addView(preview, new LayoutParams(side, side, Gravity.CENTER));
        preview.setSurfaceTextureListener(this);
    }

    @Override public void onSurfaceTextureAvailable(SurfaceTexture texture, int width, int height) {
        if (closed || !"prepare".equals(state)) return;
        try {
            camera = Camera.open(0);
            Camera.Parameters parameters = camera.getParameters();
            autofocus = parameters.getSupportedFocusModes() != null
                    && parameters.getSupportedFocusModes().contains(Camera.Parameters.FOCUS_MODE_AUTO);
            Camera.Size chosen = null;
            Camera.Size fallback = null;
            for (Camera.Size size : parameters.getSupportedPictureSizes()) {
                if (size.width <= 0 || size.height <= 0) continue;
                if (fallback == null) fallback = size;
                if (pictureWidth > 0 && pictureHeight > 0) {
                    if (size.width == pictureWidth && size.height == pictureHeight) {
                        chosen = size;
                        break;
                    }
                } else if ((size.width % 16 == 0) && (size.height % 16 == 0)) {
                    if (chosen == null || (long) size.width * size.height < (long) chosen.width * chosen.height) {
                        chosen = size;
                    }
                }
            }
            if (pictureWidth > 0 && pictureHeight > 0 && chosen == null) {
                fail("unsupported_resolution");
                return;
            }
            if (chosen == null) chosen = fallback;
            if (chosen != null) {
                selectedWidth = chosen.width;
                selectedHeight = chosen.height;
                parameters.setPictureSize(selectedWidth, selectedHeight);
            }
            parameters.setJpegQuality(70);
            if (autofocus) parameters.setFocusMode(Camera.Parameters.FOCUS_MODE_AUTO);
            camera.setParameters(parameters);
            Camera.Size size = parameters.getPreviewSize();
            float factor = Math.max(width / (float) size.width, height / (float) size.height);
            Matrix transform = new Matrix();
            transform.setScale(size.width * factor / width, size.height * factor / height,
                    width / 2f, height / 2f);
            preview.setTransform(transform);
            camera.setPreviewTexture(texture);
            camera.startPreview();
            prepareShutterSound();
        } catch (Exception error) {
            fail("无法打开相机");
        }
    }

    @Override protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        cameraTimeout = new Runnable() {
            @Override public void run() { if (!closed) fail("相机预览超时"); }
        };
        main.postDelayed(cameraTimeout, 6000L);
    }

    @Override public void onSurfaceTextureUpdated(SurfaceTexture texture) {
        if (!closed && !firstFrame && "prepare".equals(state)) {
            firstFrame = true;
            main.removeCallbacks(cameraTimeout);
            startCountdown();
        }
        if (!closed && ("countdown".equals(state) || "focus".equals(state))) postInvalidateOnAnimation();
    }

    @Override public boolean onSurfaceTextureDestroyed(SurfaceTexture texture) {
        if (!closed && camera != null) fail("相机预览已关闭");
        return true;
    }

    @Override public void onSurfaceTextureSizeChanged(SurfaceTexture texture, int w, int h) {}

    private void startCountdown() {
        countdown = new Runnable() {
            @Override public void run() {
                if (closed) return;
                if (count > 0) {
                    state = "countdown";
                    stateAt = SystemClock.uptimeMillis();
                    beep(false);
                    invalidate();
                    count--;
                    main.postDelayed(this, 1000L);
                } else {
                    state = "focus";
                    stateAt = SystemClock.uptimeMillis();
                    invalidate();
                    focusAndCapture();
                }
            }
        };
        main.postDelayed(countdown, 350L);
    }

    private void focusAndCapture() {
        cameraTimeout = new Runnable() {
            @Override public void run() { if (!closed) fail("拍摄超时"); }
        };
        main.postDelayed(cameraTimeout, 7000L);
        try {
            if (!autofocus) {
                main.postDelayed(new Runnable() {
                    @Override public void run() { capture(); }
                }, 500L);
                return;
            }
            camera.autoFocus(new Camera.AutoFocusCallback() {
                @Override public void onAutoFocus(boolean success, Camera source) {
                    if (closed) return;
                    Log.i("RokidBridge", "photo: autofocus result=" + success);
                    main.postDelayed(new Runnable() {
                        @Override public void run() { capture(); }
                    }, Math.max(0L, 650L - (SystemClock.uptimeMillis() - stateAt)));
                }
            });
        } catch (Exception error) {
            fail("无法打开相机");
        }
    }

    private void capture() {
        if (closed || !"focus".equals(state)) return;
        state = "shutter";
        stateAt = SystemClock.uptimeMillis();
        invalidate();
        // Draw the shutter transition before Camera1 stops the preview stream.
        postOnAnimationDelayed(new Runnable() {
            @Override public void run() { expose(); }
        }, 50L);
    }

    private void expose() {
        if (closed || camera == null || !"shutter".equals(state)) return;
        shutter();
        try {
            camera.takePicture(null, null, new Camera.PictureCallback() {
                @Override public void onPictureTaken(byte[] data, Camera unused) {
                    if (closed || !"shutter".equals(state)) return;
                    main.removeCallbacks(cameraTimeout);
                    releaseCamera();
                    if (data == null || data.length == 0) {
                        fail("拍照失败");
                    } else {
                        state = "sending";
                        stateAt = SystemClock.uptimeMillis();
                        invalidate();
                        host.onPhotoCaptured(data);
                    }
                }
            });
        } catch (Exception error) {
            fail("拍照失败");
        }
    }

    private void prepareShutterSound() {
        try {
            shutterSound = new MediaPlayer();
            shutterSound.setAudioStreamType(AudioManager.STREAM_MUSIC);
            shutterSound.setDataSource("/system/media/audio/ui/camera_click.ogg");
            shutterSound.prepare();
        } catch (Exception error) {
            Log.w("RokidBridge", "photo: shutter sound unavailable", error);
            if (shutterSound != null) shutterSound.release();
            shutterSound = null;
        }
    }

    private void shutter() {
        try {
            if (shutterSound != null) { shutterSound.start(); return; }
        } catch (RuntimeException error) {
            Log.w("RokidBridge", "photo: shutter playback failed", error);
        }
        beep(true);
    }

    private void beep(boolean shutter) {
        try {
            if (tone == null) tone = new ToneGenerator(AudioManager.STREAM_SYSTEM, 85);
            tone.startTone(shutter ? ToneGenerator.TONE_PROP_BEEP : ToneGenerator.TONE_PROP_ACK,
                    shutter ? 120 : 70);
        } catch (Exception ignored) {
        }
    }

    void markSent() {
        if (closed) return;
        state = "sent";
        stateAt = SystemClock.uptimeMillis();
        invalidate();
        main.postDelayed(new Runnable() {
            @Override public void run() { finish(); }
        }, 900L);
    }

    void fail(String reason) {
        if (closed) return;
        if ("error".equals(state)) return;
        if (countdown != null) main.removeCallbacks(countdown);
        if (cameraTimeout != null) main.removeCallbacks(cameraTimeout);
        releaseCamera();
        state = "error";
        stateAt = SystemClock.uptimeMillis();
        invalidate();
        host.onPhotoFailed(reason);
        main.postDelayed(new Runnable() {
            @Override public void run() { finish(); }
        }, 1200L);
    }

    private void finish() {
        if (closed) return;
        closed = true;
        if (countdown != null) main.removeCallbacks(countdown);
        if (cameraTimeout != null) main.removeCallbacks(cameraTimeout);
        releaseCamera();
        releaseTone();
        host.onPhotoFinished();
    }

    private void releaseCamera() {
        if (camera == null) return;
        try { camera.stopPreview(); } catch (Exception ignored) {}
        try { camera.release(); } catch (Exception ignored) {}
        camera = null;
    }

    private void releaseTone() {
        if (tone != null) {
            try { tone.release(); } catch (Exception ignored) {}
            tone = null;
        }
        if (shutterSound != null) {
            try { shutterSound.release(); } catch (Exception ignored) {}
            shutterSound = null;
        }
    }

    void close() {
        closed = true;
        if (countdown != null) main.removeCallbacks(countdown);
        if (cameraTimeout != null) main.removeCallbacks(cameraTimeout);
        releaseCamera();
        releaseTone();
    }

    @Override protected void dispatchDraw(Canvas canvas) {
        float diameter = Math.min(320f * getResources().getDisplayMetrics().density,
                Math.min(getWidth(), getHeight()));
        float cx = getWidth() / 2f;
        float cy = getHeight() / 2f;
        float scale = diameter / 320f;
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(Color.BLACK);
        canvas.drawRect(0, 0, getWidth(), getHeight(), paint);
        paint.setColor(Color.rgb(7, 19, 23));
        canvas.drawCircle(cx, cy, diameter / 2f, paint);
        canvas.save();
        mask.reset();
        mask.addCircle(cx, cy, diameter / 2f, Path.Direction.CW);
        canvas.clipPath(mask);
        if ("prepare".equals(state) || "countdown".equals(state) || "focus".equals(state)) {
            super.dispatchDraw(canvas);
            canvas.drawColor(0x48000000);
        }
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(Math.max(1f, 1.5f * scale));
        paint.setColor(Color.argb(75, 152, 238, 232));
        canvas.drawCircle(cx, cy, diameter / 2f - 9f * scale, paint);
        paint.setColor(Color.argb(38, 152, 238, 232));
        canvas.drawCircle(cx, cy, diameter / 2f - 27f * scale, paint);
        canvas.save();
        canvas.scale(scale, scale);
        drawContent(canvas, cx / scale, cy / scale);
        canvas.restore();
        canvas.restore();
    }

    private void drawContent(Canvas canvas, float cx, float cy) {
        paint.setTextAlign(Paint.Align.CENTER);
        paint.setTypeface(Typeface.create("sans", Typeface.BOLD));
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(TEAL);
        paint.setTextSize(10);
        canvas.drawText(kicker(), cx, cy - 62, paint);
        paint.setColor(WHITE);
        paint.setTextSize("countdown".equals(state) ? 96 : 22);
        canvas.drawText("countdown".equals(state) ? String.valueOf(count + 1) : title(), cx,
                cy + ("countdown".equals(state) ? 31 : 4), paint);
        if ("focus".equals(state)) {
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(2);
            paint.setColor(AMBER);
            float r = 47 + (float) Math.sin((SystemClock.uptimeMillis() - stateAt) / 180.0) * 4;
            canvas.drawCircle(cx, cy, r, paint);
            invalidate();
        } else if ("shutter".equals(state)) {
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(3);
            paint.setColor(WHITE);
            canvas.drawCircle(cx, cy, 27, paint);
            paint.setStyle(Paint.Style.FILL);
        } else if ("sent".equals(state)) {
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(2);
            paint.setColor(TEAL);
            canvas.drawCircle(cx, cy, 36, paint);
            paint.setStyle(Paint.Style.FILL);
            paint.setTextSize(28);
            canvas.drawText("✓", cx, cy + 10, paint);
        }
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(Color.rgb(183, 203, 204));
        paint.setTextSize(12);
        canvas.drawText(detail(), cx, cy + 67, paint);
        paint.setColor(TEAL);
        paint.setTextSize(10);
        paint.setTypeface(Typeface.create("monospace", Typeface.NORMAL));
        canvas.drawText("320dp  ·  投影安全区", cx, cy + 95, paint);
    }

    private String kicker() {
        if ("prepare".equals(state)) return "CAMERA REQUEST";
        if ("countdown".equals(state)) return "GET READY";
        if ("focus".equals(state)) return "FOCUS LOCK";
        if ("shutter".equals(state)) return "SHUTTER";
        if ("sending".equals(state)) return "UPLOADING";
        if ("sent".equals(state)) return "PHOTO SENT";
        return "PHOTO ERROR";
    }

    private String title() {
        if ("prepare".equals(state)) return "准备拍照";
        if ("focus".equals(state)) return autofocus ? "正在对焦" : "固定焦距";
        if ("shutter".equals(state)) return "拍摄中";
        if ("sending".equals(state)) return "照片回传中";
        if ("sent".equals(state)) return "";
        return "拍照失败";
    }

    private String detail() {
        if ("prepare".equals(state)) return "请保持不动";
        if ("countdown".equals(state)) return "保持不动 · 即将拍摄";
        if ("focus".equals(state)) return "保持不动 · 即将拍摄";
        if ("shutter".equals(state)) return "正在记录画面";
        if ("sending".equals(state)) return "正在发送到主机";
        if ("sent".equals(state)) return "正在恢复语音助手";
        return "请稍后重试";
    }
}
