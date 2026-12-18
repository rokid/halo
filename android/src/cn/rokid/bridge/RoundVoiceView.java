package cn.rokid.bridge;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.os.SystemClock;
import android.view.Choreographer;
import android.view.View;

/** 基于原生 API-19 绘制的圆形语音界面，用于 Alien 音箱上的 round-ui 外观。 */
final class RoundVoiceView extends View {
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final RectF oval = new RectF();
    private final android.graphics.Path contentClip = new android.graphics.Path();
    private final Bitmap qoderMark, buddyMark;
    private Choreographer choreographer;
    private boolean attached, scheduled;
    private String lastAgent = "", lastState = "";
    private long epoch = SystemClock.uptimeMillis(), transitionEpoch;
    private String transitionFrom = "", transitionTo = "";

    RoundVoiceView(android.content.Context context) {
        super(context);
        qoderMark = load(context, "qoder-duck.png");
        buddyMark = load(context, "workbuddy-mark-white.png");
        paint.setStrokeCap(Paint.Cap.ROUND);
    }

    private static Bitmap load(android.content.Context c, String name) {
        try { return BitmapFactory.decodeStream(c.getAssets().open(name)); }
        catch (Exception ignored) { return null; }
    }

    private static String theme(String agent) {
        if ("qoder".equalsIgnoreCase(agent)) return "qoder";
        if ("workbuddy".equalsIgnoreCase(agent)) return "workbuddy";
        return "blue";
    }
    private static int primary(String t) { return "qoder".equals(t) ? Color.rgb(255, 208, 102) : "workbuddy".equals(t) ? Color.rgb(1, 200, 134) : Color.rgb(77, 163, 255); }
    private static int secondary(String t) { return "qoder".equals(t) ? Color.rgb(255, 142, 54) : "workbuddy".equals(t) ? Color.rgb(34, 211, 238) : Color.rgb(124, 92, 255); }

    private void schedule() { if (attached && !scheduled) { scheduled = true; choreographer.postFrameCallback(frame); } }
    private final Choreographer.FrameCallback frame = new Choreographer.FrameCallback() {
        public void doFrame(long n) { scheduled = false; if (!attached) return; invalidate(); schedule(); }
    };
    protected void onAttachedToWindow() { super.onAttachedToWindow(); attached = true; choreographer = Choreographer.getInstance(); schedule(); }
    protected void onDetachedFromWindow() { attached = false; if (choreographer != null) choreographer.removeFrameCallback(frame); super.onDetachedFromWindow(); }

    protected void onDraw(Canvas canvas) {
        float sx = getWidth() / 640f, sy = getHeight() / 480f;
        canvas.save(); canvas.scale(sx, sy);
        String agent = theme(BridgeService.uiAgent);
        String state = normalize(BridgeService.uiState);
        String text = BridgeService.uiText == null ? "" : BridgeService.uiText;
        long now = SystemClock.uptimeMillis();
        if (!agent.equals(lastAgent)) {
            if (!lastAgent.isEmpty()) { transitionFrom = lastAgent; transitionTo = agent; transitionEpoch = now; }
            lastAgent = agent;
        }
        if (!state.equals(lastState)) { lastState = state; epoch = now; }
        float transition = transitionTo.isEmpty() ? 1f : Math.min(1f, (now - transitionEpoch) / 1100f);
        if (transition >= 1f) transitionTo = "";
        float scale = transitionTo.isEmpty() ? 1f : (float)(0.86 + 0.14 * easeOut(transition));
        canvas.drawColor(Color.BLACK);
        canvas.save(); canvas.translate(320, 240); canvas.scale(scale, scale); canvas.translate(-320, -240);
        drawAmbient(canvas, agent, now);
        drawOrbit(canvas, agent, state, now);
        drawCenter(canvas, agent, state, text, now);
        canvas.restore();
        if (!transitionTo.isEmpty()) drawTransition(canvas, transitionTo, transition, now);
        canvas.restore();
    }

    private static String normalize(String s) {
        if ("working".equals(s) || "queued".equals(s)) return "thinking";
        if ("error".equals(s)) return "done";
        return s == null || s.length() == 0 ? "idle" : s;
    }
    private static float easeOut(float x) { return 1f - (1f - x) * (1f - x); }
    private static float easeBack(float x) { float c = 1.70158f; float y = x - 1f; return y * y * ((c + 1f) * y + c) + 1f; }

    private void drawAmbient(Canvas c, String t, long now) {
        int p = primary(t), s = secondary(t);
        float pulse = .82f + .12f * (float)Math.sin((now - epoch) / 1200.0);
        paint.setStyle(Paint.Style.FILL); paint.setShader(new LinearGradient(150, 120, 490, 390, p, s, Shader.TileMode.CLAMP));
        paint.setAlpha((int)(22 * pulse)); c.drawCircle(320, 240, 116, paint); paint.setShader(null); paint.setAlpha(255);
        if ("blue".equals(t)) {
            paint.setColor(p); paint.setAlpha(55); c.drawCircle(270 + (float)Math.sin(now / 1500.0) * 28, 220, 72, paint);
            paint.setColor(s); paint.setAlpha(42); c.drawCircle(365, 275 + (float)Math.cos(now / 1300.0) * 24, 82, paint); paint.setAlpha(255);
        }
    }

    private void drawOrbit(Canvas c, String t, String state, long now) {
        int p = primary(t), s = secondary(t); float r = 158;
        paint.setStyle(Paint.Style.STROKE); paint.setStrokeWidth(state.equals("listening") ? 3 : 5); paint.setShader(new LinearGradient(120, 80, 520, 400, p, s, Shader.TileMode.CLAMP));
        oval.set(320-r, 240-r, 320+r, 240+r); float spin = (now - epoch) / 22f;
        c.drawArc(oval, spin, 210, false, paint); paint.setShader(null); paint.setColor(s); c.drawArc(oval, spin + 190, 110, false, paint);
        if ("listening".equals(state)) {
            paint.setStrokeWidth(2.4f); for (int i=0;i<60;i++) { double a = -Math.PI + i * Math.PI * 2 / 60; float wave = 18 + 22 * (float)(.5 + .5 * Math.sin(now / 120.0 + i * .73)); float x1 = 320 + (float)Math.cos(a) * 130, y1 = 240 + (float)Math.sin(a) * 130; float x2 = 320 + (float)Math.cos(a) * (130 + wave), y2 = 240 + (float)Math.sin(a) * (130 + wave); paint.setColor(Color.HSVToColor(new float[]{210 + i * 2.2f, .7f, 1f})); c.drawLine(x1,y1,x2,y2,paint); }
        }
        if ("listening".equals(state)) { float progress = Math.min(1f, (now-epoch)/12000f); paint.setColor(p); paint.setStrokeWidth(7); c.drawArc(oval, -90, progress*360, false, paint); }
        if ("done".equals(state)) { paint.setColor(p); paint.setStrokeWidth(6); c.drawArc(oval, -90, 360, false, paint); }
        paint.setStyle(Paint.Style.FILL); paint.setStrokeWidth(1);
    }

    private void drawCenter(Canvas c, String t, String state, String text, long now) {
        int p = primary(t); paint.setTextAlign(Paint.Align.CENTER); paint.setTypeface(Typeface.DEFAULT);
        if ("qoder".equals(t) && qoderMark != null) c.drawBitmap(qoderMark, null, new RectF(278, 185, 362, 276), paint);
        else if ("workbuddy".equals(t) && buddyMark != null) c.drawBitmap(buddyMark, null, new RectF(282, 188, 358, 264), paint);
        else if ("idle".equals(state)) {
            paint.setColor(p); paint.setAlpha(75); c.drawCircle(320, 225, 42, paint); paint.setAlpha(255);
        }
        if ("idle".equals(state)) {
            paint.setTextSize(20); paint.setColor(Color.WHITE); c.drawText("说「若琪」唤醒", 320, 320, paint); return;
        }
        if ("listening".equals(state)) {
            paint.setTextSize(20); paint.setColor(Color.WHITE); c.drawText("正在聆听", 320, 320, paint);
            paint.setTextSize(16); paint.setColor(Color.LTGRAY); c.drawText("说完稍等", 320, 350, paint); return;
        }
        if ("thinking".equals(state)) {
            drawTicker(c, t, now); return;
        }
        if ("speaking".equals(state)) {
            drawAnswer(c, t, text, now); return;
        }
        if ("done".equals(state)) {
            paint.setTextSize(20); paint.setColor(Color.WHITE); c.drawText("✓ 完成", 320, 320, paint);
            if (text != null && text.length() > 0) { paint.setTextSize(16); paint.setColor(Color.LTGRAY); c.drawText(ellipsize(text, 380), 320, 350, paint); }
        }
    }

    private void drawTicker(Canvas c, String t, long now) {
        String[] items = "qoder".equals(t)
                ? new String[]{"正在理解你的问题…", "检索仓库上下文…", "编写并修改代码…", "跑一遍测试…"}
                : "workbuddy".equals(t)
                ? new String[]{"正在读取今天的待办…", "合并会议记录…", "生成纪要草稿…", "准备同步到群…"}
                : new String[]{"正在理解你的意图…", "准备执行环境…", "组织回答…"};
        String line = join(items, "  ·  ") + "  ·  "; float offset = (now - epoch) / 32f % Math.max(1, measure(line));
        paint.setTextSize(18); paint.setShader(new LinearGradient(90, 0, 550, 0, primary(t), secondary(t), Shader.TileMode.MIRROR));
        c.save();
        clipContent(c);
        c.drawText(line, 550 - offset, 315, paint);
        c.drawText(line, 550 - offset + measure(line), 315, paint);
        c.restore();
        paint.setShader(null);
    }

    private void clipContent(Canvas c) {
        // Keep text inside the 158px ring with a 10px visual safety padding.
        contentClip.reset();
        contentClip.addCircle(320, 240, 148, android.graphics.Path.Direction.CW);
        c.clipPath(contentClip);
    }

    private void drawAnswer(Canvas c, String t, String text, long now) {
        String body = text == null ? "" : text.replace('\n', ' ').trim(); if (body.length() > 54) body = body.substring(0, 54) + "…";
        paint.setTextSize(17); float width = measure(body); float x = 320 - width / 2; float progress = Math.min(1f, (now - epoch) / Math.max(1200f, body.length() * 62f));
        c.save(); clipContent(c);
        int count = Math.round(body.length() * progress);
        for (int i=0;i<body.length();i++) { String ch = body.substring(i, i+1); paint.setColor(i < count ? Color.WHITE : i == count ? primary(t) : Color.argb(55,255,255,255)); if (i == count) paint.setShadowLayer(12,0,0,primary(t)); c.drawText(ch, x, 320, paint); paint.clearShadowLayer(); x += measure(ch); }
        c.restore();
    }

    private float measure(String s) { return paint.measureText(s); }
    private static String join(String[] values, String separator) { StringBuilder out = new StringBuilder(); for (int i=0;i<values.length;i++) { if (i>0) out.append(separator); out.append(values[i]); } return out.toString(); }
    private String ellipsize(String value, int maxWidth) { if (measure(value) <= maxWidth) return value; String s=value; while (s.length()>1 && measure(s+"…")>maxWidth) s=s.substring(0,s.length()-1); return s+"…"; }

    private void drawTransition(Canvas c, String t, float u, long now) {
        int p = primary(t); paint.setStyle(Paint.Style.STROKE); paint.setStrokeWidth(10 * (1-u)); paint.setColor(p); paint.setAlpha((int)(190 * (1-u))); c.drawCircle(320, 240, 150 + 120*u, paint); paint.setStyle(Paint.Style.FILL); paint.setAlpha((int)(120 * (1-u))); c.drawCircle(320,240,75*u,paint); paint.setAlpha(255);
    }
}
