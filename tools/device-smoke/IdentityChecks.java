package com.jarvis.free.smoke;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.View;
import android.view.ViewGroup;
import android.widget.EditText;
import android.widget.TextView;
import java.io.File;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONObject;

/** Real release/JNI checks. Every changed user setting and custom wake template is restored. */
public class IdentityChecks extends Instrumentation {
    private Context target;
    private Bundle args;
    private final JSONArray passed = new JSONArray();
    private final JSONObject evidence = new JSONObject();
    private SharedPreferences prefs;
    private java.util.Map<String, ?> before;
    private boolean leaveIdentityForRestart = false;
    private static final String[] KEYS = {"assistant_name", "wake_word", "tts_voice", "tts_mode", "tts_cloud_base_url", "asr_cloud_base_url", "ui_mode", "voice_wanted"};

    @Override public void onCreate(Bundle arguments) { super.onCreate(arguments); args = arguments; start(); }
    @Override public void onStart() {
        Bundle result = new Bundle();
        int code = -1;
        try {
            target = getTargetContext();
            prefs = target.getSharedPreferences("jarvis_prefs", 0);
            before = prefs.getAll();
            prefs.edit().putBoolean("voice_wanted", false).commit();
            evidence.put("phase", args.getString("phase", "settings"));
            evidence.put("device", android.os.Build.MODEL).put("android", android.os.Build.VERSION.RELEASE);
            evidence.put("version", target.getPackageManager().getPackageInfo(target.getPackageName(), 0).versionName);
            switch (args.getString("phase", "settings")) {
                case "settings": settings(); break;
                case "voices": voices(); break;
                case "remote": remote(); break;
                case "persist_write": persistWrite(); break;
                case "persist_read": persistRead(); break;
                case "wake": wake(); break;
                default: throw new IllegalArgumentException("unknown phase");
            }
        } catch (Throwable error) {
            code = 0;
            while (error instanceof java.lang.reflect.InvocationTargetException && error.getCause() != null) error = error.getCause();
            result.putString("error", android.util.Log.getStackTraceString(error));
        } finally {
            if (prefs != null && before != null) {
                SharedPreferences.Editor editor = prefs.edit();
                for (String key : KEYS) {
                    if (leaveIdentityForRestart && (key.equals("assistant_name") || key.equals("tts_voice") || key.equals("tts_mode"))) continue;
                    Object value = before.get(key);
                    if (value instanceof String) editor.putString(key, (String)value);
                    else if (value instanceof Boolean) editor.putBoolean(key, (Boolean)value);
                    else editor.remove(key);
                }
                editor.commit();
                try { call(single("com.jarvis.app.AppIcon"), "apply", target,
                    call(single("com.jarvis.app.UiMode"), "style", target)); } catch (Exception ignored) { }
            }
        }
        try { evidence.put("passed", passed); } catch (Exception ignored) { }
        result.putString("report", evidence.toString());
        finish(code, result);
    }

    private Class<?> cls(String name) throws Exception { return Class.forName(name, true, target.getClassLoader()); }
    private Object single(String name) throws Exception { return cls(name).getField("INSTANCE").get(null); }
    private Object call(Object object, String name, Object... values) throws Exception {
        for (Method method : object.getClass().getMethods()) {
            if (method.getName().equals(name) && method.getParameterTypes().length == values.length) {
                boolean match = true;
                for (int i = 0; i < values.length; i++) {
                    Class<?> type = method.getParameterTypes()[i];
                    if (values[i] != null && !type.isPrimitive() && !type.isInstance(values[i])) match = false;
                }
                if (match) return method.invoke(object, values);
            }
        }
        throw new NoSuchMethodException(name);
    }
    private void check(boolean condition, String name) throws Exception {
        if (!condition) throw new AssertionError(name);
        passed.put(name);
        Bundle status = new Bundle(); status.putString("stream", "PASS " + name + "\n"); sendStatus(0, status);
    }
    private View find(View view, String text, boolean description) {
        if (description ? text.contentEquals(view.getContentDescription() == null ? "" : view.getContentDescription())
                : view instanceof TextView && text.equals(((TextView)view).getText().toString())) return view;
        if (view instanceof ViewGroup) for (int i = 0; i < ((ViewGroup)view).getChildCount(); i++) {
            View found = find(((ViewGroup)view).getChildAt(i), text, description);
            if (found != null) return found;
        }
        return null;
    }
    private Activity section(String name) throws Exception {
        Intent intent = new Intent().setClassName(target, "com.jarvis.app.ui.JarvisActivity")
            .putExtra("force_modern", true).putExtra("open_section", name)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
        Activity activity = startActivitySync(intent);
        waitForIdleSync(); SystemClock.sleep(500);
        return activity;
    }
    private void input(final Activity activity, final String label, final String text) {
        runOnMainSync(() -> {
            EditText field = (EditText)find(activity.getWindow().getDecorView(), label, true);
            if (field == null) throw new AssertionError("Missing field " + label);
            field.setText(text);
        });
    }
    private void click(final Activity activity, final String text) {
        runOnMainSync(() -> {
            View button = find(activity.getWindow().getDecorView(), text, false);
            while (button != null && !button.isClickable() && button.getParent() instanceof View) button = (View)button.getParent();
            if (button == null || !button.performClick()) throw new AssertionError("Missing control " + text);
        });
        waitForIdleSync(); SystemClock.sleep(150);
    }
    private Object function0(Object result) throws Exception {
        return Proxy.newProxyInstance(target.getClassLoader(), new Class<?>[] {cls("kotlin.jvm.functions.Function0")},
            (proxy, method, values) -> method.getName().equals("invoke") ? result : null);
    }
    private void settings() throws Exception {
        Object settings = single("com.jarvis.app.JarvisSettings");
        Object ui = single("com.jarvis.app.UiMode");
        Class<?> styleType = cls("com.jarvis.core.startup.UiStyle");
        for (String style : new String[] {"CLASSIC", "MODERN", "PREMIUM"}) {
            final Object value = Enum.valueOf((Class)styleType, style);
            runOnMainSync(() -> { try { call(ui, "set", target, value); } catch (Exception e) { throw new RuntimeException(e); } });
            Activity activity = section("Характер и ответы");
            input(activity, "Имя ассистента", "  Пятница  "); click(activity, "Сохранить имя");
            check("Пятница".equals(call(settings, "assistantName", target)), style + " saves and trims the name through the real UI");
            input(activity, "Имя ассистента", "123"); click(activity, "Сохранить имя");
            check("Пятница".equals(call(settings, "assistantName", target)), style + " rejects invalid names without losing the previous name");
            activity = section("Голос и слух");
            check(find(activity.getWindow().getDecorView(), "Новое слово активации", true) != null, style + " exposes custom wake enrollment");
            check(find(activity.getWindow().getDecorView(), "Апрель", false) != null && find(activity.getWindow().getDecorView(), "Сова", false) != null
                && find(activity.getWindow().getDecorView(), "Ксения", false) != null, style + " exposes all female voices");
            activity = section("Характер и ответы");
            check("Пятница".equals(call(settings, "assistantName", target)), style + " preserves name after reopening settings");
            input(activity, "Имя ассистента", ""); click(activity, "Сохранить имя");
            check("Джарвис".equals(call(settings, "assistantName", target)), style + " blank name resets to Jarvis");
        }
        call(settings, "setAssistantName", target, "Пятница");
        Object responder = cls("com.jarvis.brain.DialogueResponder").getConstructor(Context.class, String.class,
            cls("kotlin.jvm.functions.Function0"), cls("kotlin.jvm.functions.Function0"))
            .newInstance(target, "CLASSIC", null, function0("Пятница"));
        String reply = (String)call(responder, "respond", "как тебя зовут", java.util.Collections.emptyList(), "");
        check(reply.contains("Пятница"), "offline identity uses the chosen name");
        check(!"Пятница".equals(call(settings, "wakeWord", target)), "changing the name does not silently replace the wake template");
        evidence.put("offline_reply", reply);
    }

    private void voices() throws Exception {
        Object catalog = single("com.jarvis.app.VoiceCatalog");
        Object neverCancel = function0(false);
        prefs.edit().putString("tts_cloud_base_url", "").putString("asr_cloud_base_url", "").commit();
        File directory = new File(target.getExternalFilesDir(null), "identity-evidence"); directory.mkdirs();
        JSONArray audio = new JSONArray();
        int previousHash = 0;
        for (String id : new String[] {"april", "sova", "xenia"}) {
            check((Boolean)call(catalog, "select", target, id), id + " can be selected in the real catalog");
            Object bridge = cls("com.jarvis.app.tts.HybridTtsBridge").getConstructor(Context.class, String.class, cls("kotlin.jvm.functions.Function0"))
                .newInstance(target, id, function0(null));
            Object result = call(bridge, "synthesize", "Добрый день. Теперь я отвечаю выбранным голосом.", neverCancel, 0);
            float[] samples = (float[])call(result, "getSamples");
            int rate = (Integer)call(result, "getSampleRateHz");
            double energy = 0; float peak = 0;
            for (float sample : samples) { energy += sample * sample; peak = Math.max(peak, Math.abs(sample)); }
            check(rate == 22050 && samples.length > rate && peak > 0.02 && Math.sqrt(energy / samples.length) > 0.005,
                id + " produces real audible PCM at the correct sample rate");
            check("tts.local.core".equals(call(result, "getProvider")), id + " uses local native synthesis without a server");
            int hash = java.util.Arrays.hashCode(samples);
            if (id.equals("sova")) check(hash != previousHash, "April and Sova produce different voices");
            previousHash = hash;
            byte[] pcm = new byte[samples.length * 2];
            for (int i = 0; i < samples.length; i++) { short n = (short)(Math.max(-1f, Math.min(1f, samples[i])) * 32767); pcm[2*i] = (byte)n; pcm[2*i+1] = (byte)(n >> 8); }
            Files.write(new File(directory, id + ".pcm").toPath(), pcm);
            audio.put(new JSONObject().put("voice", id).put("samples", samples.length).put("rate", rate).put("rms", Math.sqrt(energy / samples.length)));
        }
        check(!(Boolean)call(catalog, "select", target, "unknown"), "unknown voice is rejected");
        call(catalog, "select", target, "sova");
        Object speaker = cls("com.jarvis.app.JarvisSpeaker").getConstructor(Context.class).newInstance(target);
        try {
            for (String id : new String[] {"april", "sova", "jarvis"}) {
                call(catalog, "select", target, id);
                CountDownLatch loaded = new CountDownLatch(1);
                Object ready = Proxy.newProxyInstance(target.getClassLoader(), new Class<?>[] {cls("kotlin.jvm.functions.Function0")},
                    (proxy, method, values) -> { if (method.getName().equals("invoke")) loaded.countDown(); return null; });
                call(speaker, "reloadVoice", ready);
                check(loaded.await(60, TimeUnit.SECONDS), id + " reloads on the same speaker without restarting the process");
                if (!id.equals("jarvis")) {
                    CountDownLatch finished = new CountDownLatch(1);
                    Object complete = Proxy.newProxyInstance(target.getClassLoader(), new Class<?>[] {cls("kotlin.jvm.functions.Function0")},
                        (proxy, method, values) -> { if (method.getName().equals("invoke")) finished.countDown(); return null; });
                    call(speaker, "speakResponse", "Так теперь звучит мой голос.", complete, null, null);
                    check(finished.await(45, TimeUnit.SECONDS), id + " completes playback through the real Free speaker");
                    check(id.equals(call(call(speaker, "getLastTtsTelemetry"), "getTtsVoice")), id + " playback uses the newly selected model");
                }
            }
        } finally { call(speaker, "release"); }
        check((Boolean)call(catalog, "select", target, "jarvis"), "switching back to the original voice works");
        evidence.put("audio", audio);
    }

    private String coreState(Object core) throws Exception { return (String)call(core, "status"); }
    private File persistenceBackup() { return new File(target.getExternalFilesDir(null), "identity-restart-backup.json"); }
    private void persistWrite() throws Exception {
        check(!persistenceBackup().exists(), "there is no unfinished persistence fixture");
        JSONObject backup = new JSONObject();
        for (String key : new String[] {"assistant_name", "tts_voice", "tts_mode"}) backup.put(key, before.containsKey(key) ? before.get(key) : JSONObject.NULL);
        Files.write(persistenceBackup().toPath(), backup.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
        check((Boolean)call(single("com.jarvis.app.JarvisSettings"), "setAssistantName", target, "Пятница"), "restart fixture saves the name to disk");
        check((Boolean)call(single("com.jarvis.app.VoiceCatalog"), "select", target, "sova"), "restart fixture saves the selected female voice");
        leaveIdentityForRestart = true;
    }
    private void persistRead() throws Exception {
        JSONObject backup = new JSONObject(new String(Files.readAllBytes(persistenceBackup().toPath()), java.nio.charset.StandardCharsets.UTF_8));
        java.util.Map<String, Object> restored = new java.util.HashMap<>(before);
        for (String key : new String[] {"assistant_name", "tts_voice", "tts_mode"}) {
            if (backup.isNull(key)) restored.remove(key); else restored.put(key, backup.getString(key));
        }
        before = restored;
        try {
            check("Пятница".equals(call(single("com.jarvis.app.JarvisSettings"), "assistantName", target)), "name survives a completely new Android process");
            check("sova".equals(call(single("com.jarvis.app.VoiceCatalog"), "selectedId", target)), "selected female voice survives a completely new Android process");
        } finally { Files.deleteIfExists(persistenceBackup().toPath()); }
    }
    private void remote() throws Exception {
        Object catalog = single("com.jarvis.app.VoiceCatalog");
        prefs.edit().putString("tts_cloud_base_url", args.getString("url", "http://127.0.0.1:18787")).commit();
        check((Boolean)call(catalog, "select", target, "xenia"), "Xenia server voice is selected");
        Object bridge = cls("com.jarvis.app.tts.HybridTtsBridge").getConstructor(Context.class, String.class, cls("kotlin.jvm.functions.Function0"))
            .newInstance(target, "xenia", function0(null));
        Object result = call(bridge, "synthesize", "Добрый день. Меня зовут Ксения.", function0(false), 0);
        check("tts.cloud.openai_speech".equals(call(result, "getProvider")), "Xenia reaches the real Silero HTTP server through the production bridge");
        check(((Integer)call(result, "getSampleRateHz")) == 24000, "Silero WAV rate is decoded as 24000 Hz");
        check(((float[])call(result, "getSamples")).length > 24000, "Silero returns a complete spoken phrase");
        check(!(Boolean)call(result, "getFallback"), "successful Silero speech does not fall back to Sova");
        evidence.put("provider", call(result, "getProvider")).put("sample_rate", call(result, "getSampleRateHz"));
    }
    private void awaitState(Object core, String state, long timeout) throws Exception {
        long until = SystemClock.elapsedRealtime() + timeout;
        while (SystemClock.elapsedRealtime() < until) {
            String actual = coreState(core);
            if (state.equals(actual)) return;
            if (actual.equals("ERROR")) throw new AssertionError("hearing entered ERROR");
            SystemClock.sleep(100);
        }
        throw new AssertionError("hearing did not become " + state + ": " + coreState(core));
    }
    private void play(File fixture) throws Exception {
        android.media.MediaPlayer player = new android.media.MediaPlayer();
        CountDownLatch done = new CountDownLatch(1);
        try {
            player.setAudioAttributes(new android.media.AudioAttributes.Builder().setUsage(android.media.AudioAttributes.USAGE_MEDIA).build());
            player.setDataSource(fixture.getAbsolutePath()); player.setOnCompletionListener(p -> done.countDown());
            player.prepare(); player.start();
            if (!done.await(45, TimeUnit.SECONDS)) throw new AssertionError("fixture playback timeout");
        } finally { player.release(); }
    }
    private Object wakeEnrollment(Object core) throws Exception { return call(call(core, "getWakeEnrollment"), "getValue"); }
    private void wake() throws Exception {
        Activity activity = section("Голос и слух");
        Object core = single("com.jarvis.app.FreeCore");
        File template = new File(target.getFilesDir(), "custom_wake.bin");
        byte[] original = template.isFile() ? Files.readAllBytes(template.toPath()) : null;
        android.media.AudioManager audio = target.getSystemService(android.media.AudioManager.class);
        int volume = audio.getStreamVolume(android.media.AudioManager.STREAM_MUSIC);
        File fixtures = new File(target.getExternalFilesDir(null), "identity-fixtures");
        try {
            call(core, "get", target); call(core, "voiceLock", false); call(core, "power", target, true);
            awaitState(core, "READY", 90000);
            check(!(Boolean)call(core, "enrollWakeWord", "123"), "invalid wake text is rejected by the recording API");
            input(activity, "Новое слово активации", "Пятница"); click(activity, "Записать 5 дублей");
            SystemClock.sleep(300);
            check((Boolean)call(wakeEnrollment(core), "getRecording"), "real UI starts five-sample recording on Free JNI");
            click(activity, "Отменить запись"); SystemClock.sleep(300);
            check(!(Boolean)call(wakeEnrollment(core), "getRecording"), "cancel stops native recording");
            check(original == null ? !template.exists() : java.util.Arrays.equals(original, Files.readAllBytes(template.toPath())), "cancelling preserves the previous template");
            check((Boolean)call(core, "enrollWakeWord", "Пятница"), "a new native recording can start after cancelling");
            audio.setStreamVolume(android.media.AudioManager.STREAM_MUSIC, Math.max(4, audio.getStreamMaxVolume(android.media.AudioManager.STREAM_MUSIC) * 2 / 3), 0);
            play(new File(fixtures, "device-piper-enroll.wav"));
            long until = SystemClock.elapsedRealtime() + 15000;
            while ((Boolean)call(wakeEnrollment(core), "getRecording") && SystemClock.elapsedRealtime() < until) SystemClock.sleep(100);
            evidence.put("enrollment", String.valueOf(wakeEnrollment(core)));
            check(!(Boolean)call(wakeEnrollment(core), "getRecording") && ((Integer)call(wakeEnrollment(core), "getGot")) == 5,
                "native enrollment accepts all five acoustic repetitions");
            check(template.isFile(), "five acoustic repetitions create the real custom wake template");
            check("Пятница".equals(call(single("com.jarvis.app.JarvisSettings"), "wakeWord", target)), "UI metadata follows only the successfully saved template");
            call(core, "power", target, false);
            call(core, "power", target, true); awaitState(core, "READY", 30000);
            play(new File(fixtures, "device-piper-wake.wav"));
            String state = coreState(core);
            evidence.put("state_after_custom_word", state);
            check(state.equals("LISTENING"), "custom word activates the real microphone after hearing restart");
            call(core, "cancelListen"); SystemClock.sleep(200);
            call(core, "power", target, false);
            check((Boolean)call(core, "clearWakeWord", target), "reset removes the template while hearing is off");
            check(!template.exists(), "reset returns to the default wake word");
        } finally {
            call(core, "cancelWakeWordEnrollment"); call(core, "power", target, false);
            if (original != null) Files.write(template.toPath(), original); else Files.deleteIfExists(template.toPath());
            audio.setStreamVolume(android.media.AudioManager.STREAM_MUSIC, volume, 0);
        }
    }
}
