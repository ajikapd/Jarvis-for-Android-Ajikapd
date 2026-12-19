package com.jarvis.free.smoke;

import android.app.Instrumentation;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.SystemClock;
import org.json.JSONArray;
import org.json.JSONObject;
import java.lang.reflect.Method;

/** On-device checks against the real release and JNI; invoked explicitly by adb am instrument. */
public class DeviceChecks extends Instrumentation {
    private Bundle args;
    private Context target;
    private final JSONArray passed = new JSONArray();
    private final JSONObject evidence = new JSONObject();
    private static final String LEGACY = "проверка миграции";
    private static final String RECORDER = "com.android.soundrecorder";
    @Override public void onCreate(Bundle arguments) { super.onCreate(arguments); args = arguments; start(); }
    @Override public void onStart() {
        Bundle result = new Bundle();
        try {
            target = getTargetContext();
            String phase = args.getString("phase", "smoke");
            evidence.put("phase", phase).put("version", target.getPackageManager().getPackageInfo(target.getPackageName(), 0).versionName);
            if (phase.equals("legacy")) legacy();
            else if (phase.equals("smoke")) smoke();
            else if (phase.equals("timer_arm")) timerArm();
            else if (phase.equals("timer_check")) timerCheck();
            else if (phase.equals("timer_fixture")) timerFixture();
            else if (phase.equals("restart")) restart();
            else if (phase.equals("retry")) retry();
            else if (phase.equals("intents")) intents();
            else if (phase.equals("maps")) maps();
            else if (phase.equals("pin")) pin();
            else if (phase.equals("shortcut")) shortcut();
            else if (phase.equals("interfaces")) interfaces();
            else if (phase.equals("learning")) learning();
            else if (phase.equals("learning_duration")) learningDuration();
            else if (phase.equals("duration_units")) durationUnits();
            else if (phase.equals("personal_dialogs")) personalDialogs();
            else if (phase.equals("app_icons")) appIcons();
            else if (phase.equals("builtin_delete")) builtinDelete();
            else if (phase.equals("icon_fixture")) iconFixture();
            else if (phase.equals("ui_polish")) uiPolish();
            else if (phase.equals("audio")) audio();
            else if (phase.equals("state")) evidence.put("state", api(op("state")));
            else throw new IllegalArgumentException("Unknown phase");
            evidence.put("passed", passed);
            result.putString("report", evidence.toString());
            finish(-1, result);
        } catch (Throwable e) {
            while (e instanceof java.lang.reflect.InvocationTargetException && e.getCause() != null) e = e.getCause();
            result.putString("error", android.util.Log.getStackTraceString(e));
            result.putString("partial", evidence.toString());
            finish(0, result);
        }
    }
    private Class<?> cls(String name) throws Exception { return Class.forName(name, true, target.getClassLoader()); }
    private Object singleton(String name) throws Exception { return cls(name).getField("INSTANCE").get(null); }
    private Object invoke(Object object, String method, Object... values) throws Exception {
        for (Method m : object.getClass().getMethods()) {
            if (!m.getName().equals(method) || m.getParameterTypes().length != values.length) continue;
            boolean match = true;
            Class<?>[] types = m.getParameterTypes();
            for (int i = 0; i < values.length; i++) if (values[i] != null && !types[i].isPrimitive() && !types[i].isInstance(values[i])) match = false;
            if (match) return m.invoke(object, values);
        }
        throw new NoSuchMethodException(method);
    }
    private void check(boolean ok, String name) throws Exception {
        if (!ok) throw new AssertionError(name);
        passed.put(name);
        Bundle b = new Bundle(); b.putString("stream", "PASS " + name + "\n"); sendStatus(0, b);
    }
    private JSONObject op(String name) throws Exception { return new JSONObject().put("op", name); }
    private void audio() throws Exception {
        android.media.AudioManager audio = target.getSystemService(android.media.AudioManager.class);
        Object duck = singleton(target.getPackageName().equals("com.jarvis.pro")
            ? "com.jarvis.app.core.MediaDuck" : "com.jarvis.tools.MediaDuck");
        final int stream = android.media.AudioManager.STREAM_MUSIC;
        final int original = audio.getStreamVolume(stream);
        final int baseline = Math.min(6, audio.getStreamMaxVolume(stream));
        evidence.put("media_active_before", audio.isMusicActive()).put("original_volume", original);
        try {
            audio.setStreamVolume(stream, baseline, 0);
            for (int i = 0; i < 3; i++) {
                invoke(duck, "onWake", target);
                check(audio.getStreamVolume(stream) == baseline, "wake " + i + " preserves media volume");
                invoke(duck, "onSpeaking", target);
                check(audio.getStreamVolume(stream) == baseline, "speech " + i + " preserves media volume");
                invoke(duck, "onAssistantIdle", target);
                SystemClock.sleep(250);
                check(audio.getStreamVolume(stream) == baseline, "idle " + i + " preserves media volume");
                check(String.valueOf(invoke(duck, "debugState", target)).contains("focus=false"), "idle " + i + " releases audio focus");
            }
            invoke(duck, "onWake", target);
            invoke(duck, "onAssistantIdle", target);
            check(String.valueOf(invoke(duck, "debugState", target)).contains("focus=false"), "silence releases audio focus");
            invoke(duck, "onWake", target);
            audio.setStreamVolume(stream, 3, 0);
            invoke(duck, "onSpeaking", target);
            invoke(duck, "onAssistantIdle", target);
            SystemClock.sleep(1_000);
            check(audio.getStreamVolume(stream) == 3, "manual volume survives completion and old callbacks");
            invoke(duck, "onWake", target);
            int set = (Integer) invoke(duck, "applyVolumeSet", target, 40.0);
            invoke(duck, "onSpeaking", target);
            invoke(duck, "onAssistantIdle", target);
            SystemClock.sleep(1_000);
            check(audio.getStreamVolume(stream) == set && set > 0, "explicit volume survives completion");
            invoke(duck, "applyVolumeSet", target, 0.0);
            invoke(duck, "onAssistantIdle", target);
            SystemClock.sleep(1_000);
            check(audio.getStreamVolume(stream) == 0, "explicit mute stays muted");
            invoke(duck, "restoreMutedVolume", target);
            check(audio.getStreamVolume(stream) == set, "unmute restores the previous audible volume");
            evidence.put("final_audio_state", invoke(duck, "debugState", target));
        } finally {
            invoke(duck, "onAssistantIdle", target);
            audio.setStreamVolume(stream, original, 0);
        }
    }
    private JSONObject api(JSONObject input) throws Exception {
        return (JSONObject) invoke(singleton("com.jarvis.app.FreeCommands"), "api", target, input);
    }
    private JSONObject ok(JSONObject input) throws Exception {
        JSONObject value = api(input);
        if (value.has("error")) throw new AssertionError(value.getString("error"));
        return value;
    }
    private Object run(JSONObject input) throws Exception {
        Object response = invoke(singleton("com.jarvis.app.FreeCommands"), "operation", target, input);
        evidence.put("last_reply", invoke(response, "getReplyText"));
        if (!"PROCESSED".equals(String.valueOf(invoke(response, "getStatus")))) throw new AssertionError("Execution failed: " + invoke(response, "getReplyText"));
        return response;
    }
    private Object text(String value) throws Exception {
        Class<?> sourceClass=cls("com.jarvis.core.common.model.RequestSource");
        Object source=Enum.valueOf((Class)sourceClass,"TEXT");
        Object request=cls("com.jarvis.core.common.model.UserRequest").getConstructor(String.class,sourceClass,String.class,long.class,String.class,String.class,boolean.class)
            .newInstance(value,source,java.util.UUID.randomUUID().toString(),System.currentTimeMillis(),"ru",null,false);
        Object response=invoke(invoke(singleton("com.jarvis.app.BrainGraph"),"build",target),"process",request);
        evidence.put("last_reply",invoke(response,"getReplyText"));
        if (!"PROCESSED".equals(String.valueOf(invoke(response,"getStatus")))) throw new AssertionError("Text execution failed: " + invoke(response,"getReplyText"));
        return response;
    }
    private JSONObject voice(String s) throws Exception { return op("voice").put("text", s); }
    private JSONObject app(String pkg, String label) throws Exception { return new JSONObject().put("package", pkg).put("label", label); }
    private JSONObject lastRun() throws Exception { JSONArray runs = ok(op("state")).getJSONArray("runs"); return runs.getJSONObject(runs.length() - 1); }
    private JSONObject timer() throws Exception { return new JSONObject(target.getSharedPreferences("jarvis_durable_timer", 0).getString("state", "{}")); }
    private void foreground() throws Exception {
        final Intent intent = new Intent().setClassName(target, "com.jarvis.app.FreeCommandsActivity").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
        startActivitySync(intent);
        waitForIdleSync();
        SystemClock.sleep(400);
    }
    private android.app.Activity screen(final Intent intent) throws Exception {
        intent.setClassName(target, "com.jarvis.app.FreeCommandsActivity").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
        android.app.Activity activity = startActivitySync(intent);
        SystemClock.sleep(700); waitForIdleSync();
        return activity;
    }
    private android.view.View find(android.view.View v, String text) {
        if (v instanceof android.widget.TextView && ((android.widget.TextView) v).getText().toString().equals(text)) return v;
        if (v instanceof android.view.ViewGroup) {
            android.view.ViewGroup group = (android.view.ViewGroup) v;
            for (int i = 0; i < group.getChildCount(); i++) { android.view.View found = find(group.getChildAt(i), text); if (found != null) return found; }
        }
        return null;
    }
    private void click(final android.app.Activity a, final String text) throws Exception {
        runOnMainSync(new Runnable() { public void run() {
            android.view.View button = find(a.getWindow().getDecorView(), text);
            while (button != null && !button.isClickable() && button.getParent() instanceof android.view.View) button = (android.view.View)button.getParent();
            if (button == null || !button.performClick()) throw new AssertionError("Missing button " + text);
        } });
        SystemClock.sleep(700); waitForIdleSync();
    }
    private void waitForText(final android.app.Activity a, final String text) throws Exception {
        for (int attempt = 0; attempt < 80; attempt++) {
            final android.view.View[] found = new android.view.View[1];
            runOnMainSync(new Runnable() { public void run() { found[0] = find(a.getWindow().getDecorView(), text); } });
            if (found[0] != null) return;
            SystemClock.sleep(100);
        }
        throw new AssertionError("Timed out waiting for text " + text);
    }
    private void legacy() throws Exception {
        Class<?> mode = cls("com.jarvis.core.routines.ReadyMode");
        Object study = Enum.valueOf((Class) mode, "STUDY");
        Object travel = Enum.valueOf((Class) mode, "TRAVEL");
        Object prefs = cls("com.jarvis.app.PrefsReadyRoutines").getConstructor(Context.class).newInstance(target);
        Object notes = cls("com.jarvis.core.routines.ReadyApp").getConstructor(String.class, String.class).newInstance("com.miui.notes", "Заметки");
        Object maps = cls("com.jarvis.core.routines.ReadyApp").getConstructor(String.class, String.class).newInstance("com.google.android.apps.maps", "Google Карты");
        check((Boolean) invoke(prefs, "setApp", study, notes), "legacy app selected");
        check((Boolean) invoke(prefs, "setApp", travel, maps), "legacy maps selected");
        Object routine = cls("com.jarvis.core.routines.ReadyRoutine").getConstructor(mode, int.class).newInstance(study, 40);
        check((Boolean) invoke(prefs, "saveAlias", LEGACY, routine), "legacy forty minute alias saved by beta.1 code");
        evidence.put("legacy_preferences", target.getSharedPreferences("jarvis_ready_routines", 0).getAll().toString());
    }
    private JSONObject command(String name) throws Exception {
        JSONArray cs = ok(op("state")).getJSONArray("commands");
        for (int i = 0; i < cs.length(); i++) if (cs.getJSONObject(i).optString("name").equals(name)) return cs.getJSONObject(i);
        throw new AssertionError("Missing command: " + name);
    }
    private JSONObject commandById(String id) throws Exception {
        JSONArray cs = ok(op("state")).getJSONArray("commands");
        for (int i = 0; i < cs.length(); i++) if (cs.getJSONObject(i).optString("id").equals(id)) return cs.getJSONObject(i);
        throw new AssertionError("Missing command ID: " + id);
    }
    private void smoke() throws Exception {
        foreground();
        check(command(LEGACY).getJSONArray("steps").getJSONObject(0).getInt("seconds") == 2400, "migration preserves name and forty minutes");
        check(target.getSharedPreferences("jarvis_ready_routines", 0).getString("app_STUDY", "").contains("com.miui.notes"), "migration preserves chosen app");
        run(voice(LEGACY));
        check(lastRun().getJSONArray("steps").getJSONObject(1).getString("status").equals("success"), "migrated study executes notes and timer");
        run(voice("отмени таймер"));
        foreground();
        ok(voice("запиши команду Репетиция"));
        ok(voice("готово"));
        check(ok(op("state")).getJSONObject("draft").getJSONArray("steps").length() == 0, "empty ready does not execute");
        ok(voice("таймер на двенадцать минут"));
        ok(voice("убери последний шаг"));
        check(ok(op("state")).getJSONObject("draft").getJSONArray("steps").length() == 0, "voice undo removes last step");
        ok(voice("таймер на двенадцать минут"));
        ok(voice("открой диктофон"));
        ok(voice("готово"));
        check(!timer().has("id"), "recording creates no timer");
        JSONObject draft = ok(op("state")).getJSONObject("draft");
        JSONArray steps = draft.getJSONArray("steps");
        steps.getJSONObject(1).put("app", app(RECORDER, "Диктофон"));
        ok(op("draft_save").put("name", "Репетиция").put("steps", steps));
        run(op("start").put("id", draft.getString("id")).put("testing", true));
        JSONObject saved = command("репетиция");
        check(saved.getBoolean("active") && ok(op("state")).isNull("draft"), "successful verification activates command");
        foreground();
        run(voice("Джарвис, репетиция на пять минут"));
        check(lastRun().getJSONArray("steps").getJSONObject(0).getJSONObject("step").getInt("seconds") == 300, "one run uses five minutes");
        check(command("репетиция").getJSONArray("steps").getJSONObject(0).getInt("seconds") == 720, "saved command keeps twelve minutes");
        long end = timer().getLong("elapsed");
        run(voice("добавь пять"));
        check(timer().getLong("elapsed") == end + 300000, "add five extends remaining duration");
        long start = timer().getLong("start");
        run(voice("нет на сорок"));
        check(timer().getLong("elapsed") == start + 2400000, "correction uses original start");
        run(voice("сколько осталось"));
        run(voice("отмени таймер"));
        check(!timer().has("id"), "cancel removes durable timer");
        foreground();
        run(voice("репетиция"));
        check(lastRun().getJSONArray("steps").getJSONObject(0).getJSONObject("step").getInt("seconds") == 720, "ordinary next run returns to twelve minutes");
        run(voice("отмени таймер"));
        JSONObject file = ok(op("export").put("id", saved.getString("id")));
        check(!file.toString().contains(RECORDER) && !file.toString().contains("address"), "export omits app and address");
        String before = timer().toString();
        JSONObject invalid = new JSONObject(file.toString()); invalid.getJSONArray("steps").getJSONObject(1).put("kind", "shell");
        check(api(op("import").put("file", invalid)).has("error") && timer().toString().equals(before), "unknown import is rejected before execution");
        file.put("name", "копия репетиции");
        ok(op("import").put("file", file));
        JSONObject imported = ok(op("state")).getJSONObject("draft");
        check(imported.getJSONArray("steps").getJSONObject(1).isNull("app") && !imported.getBoolean("active"), "import is an unbound inactive draft");
        imported.getJSONArray("steps").getJSONObject(1).put("app", app(RECORDER, "Диктофон"));
        ok(op("draft_save").put("name", "копия репетиции").put("steps", imported.getJSONArray("steps")));
        foreground();
        run(op("start").put("id", imported.getString("id")).put("testing", true));
        String id = command("копия репетиции").getString("id");
        ok(op("rename").put("id", id).put("name", "переименованная репетиция"));
        foreground();
        run(op("start").put("id", id));
        check(lastRun().getString("command_id").equals(id), "stable ID runs after rename");
        ok(op("delete").put("id", id));
        check(api(op("start").put("id", id)).has("error"), "deleted shortcut target is rejected");
        run(voice("отмени таймер"));
        ok(op("later_add").put("text", "https://example.com/jarvis-device-check"));
        ok(voice("Запомни, на чём я остановился: проверил микрофон, дальше Bluetooth"));
        ok(voice("Запомни, на чём я остановился: новая проверка"));
        JSONObject state = ok(op("state"));
        check(state.getJSONObject("memo").getString("text").contains("микрофон") && !state.isNull("replacement"), "existing memo requires explicit replacement");
        ok(op("memo_replace").put("accept", false));
        target.getSharedPreferences("free_device_smoke", 0).edit().putString("command_id", saved.getString("id")).commit();
        check(target.getPackageManager().getLaunchIntentForPackage(RECORDER) != null, "real recorder is installed");
        evidence.put("command_id", saved.getString("id"));
    }
    private void restart() throws Exception {
        JSONObject state = ok(op("state"));
        check(state.getJSONObject("memo").getString("text").contains("Bluetooth"), "memo survives a new process");
        int count = state.getJSONArray("later").length();
        check(count > 0 && state.getJSONArray("later").getJSONObject(count - 1).getString("text").contains("example.com/jarvis-device-check"), "saved link survives a new process");
        ok(voice("я закончил"));
        check(ok(op("state")).isNull("memo") && ok(op("state")).getJSONArray("later").length() == count, "finished clears memo only");
    }
    private void timerArm() throws Exception {
        Object timers = singleton("com.jarvis.tools.DurableTimer");
        invoke(timers, "cancel", target);
        Object schedule = invoke(timers, "change", target, null, Long.parseLong(args.getString("seconds", "15")));
        String id = (String) invoke(schedule, "getId");
        target.getSharedPreferences("free_device_smoke", 0).edit().putString("timer_id", id).putLong("deadline", (Long) invoke(schedule, "getEndElapsed")).commit();
        evidence.put("timer", timer());
        check(!timer().getBoolean("fired"), "timer persisted before process exits");
        if ("true".equals(args.getString("die"))) {
            evidence.put("killed_pid", android.os.Process.myPid());
            Bundle b = new Bundle(); b.putString("stream", evidence.toString() + "\nKILLING_PROCESS_WITHOUT_FORCE_STOP\n"); sendStatus(0, b);
            android.os.Process.killProcess(android.os.Process.myPid());
        }
    }
    private void timerFixture() throws Exception {
        ok(voice("запиши команду тест сигнала"));
        ok(voice("таймер на тридцать секунд"));
        ok(voice("готово"));
        String id = ok(op("state")).getJSONObject("draft").getString("id");
        String runId = ok(op("start").put("id", id).put("testing", true)).getString("run_id");
        ok(op("next").put("run_id", runId));
        ok(op("result").put("run_id", runId).put("index", 0).put("ok", true));
        check(commandById(id).getBoolean("active"), "isolated timer fixture is ready for an ordinary launcher intent");
        evidence.put("command_id", id);
    }
    private void timerCheck() throws Exception {
        String id = target.getSharedPreferences("free_device_smoke", 0).getString("timer_id", "");
        if ("shortcut".equals(args.getString("source"))) {
            String commandId = args.getString("command_id", "");
            JSONArray runs = ok(op("state")).getJSONArray("runs");
            for (int i = runs.length() - 1; i >= 0; i--) {
                JSONObject run = runs.getJSONObject(i);
                if (commandId.equals(run.getString("command_id"))) {
                    id = run.getJSONArray("steps").getJSONObject(0).getJSONObject("data").getString("timer_id");
                    break;
                }
            }
        }
        check(timer().getString("id").equals(id) && timer().getBoolean("fired"), "system alarm claims the scheduled timer");
        check(!(Boolean) invoke(singleton("com.jarvis.tools.DurableTimer"), "claim", target, id), "duplicate signal cannot claim timer again");
        evidence.put("timer", timer());
        invoke(singleton("com.jarvis.tools.DurableTimer"), "cancel", target);
    }
    private void retry() throws Exception {
        foreground();
        JSONObject source = command("репетиция");
        JSONObject file = ok(op("export").put("id", source.getString("id"))).put("name", "проверка повтора");
        ok(op("import").put("file", file));
        JSONObject draft = ok(op("state")).getJSONObject("draft");
        draft.getJSONArray("steps").getJSONObject(1).put("app", app(RECORDER, "Диктофон"));
        ok(op("draft_save").put("name", "проверка повтора").put("steps", draft.getJSONArray("steps")));
        String runId = ok(op("start").put("id", draft.getString("id")).put("testing", true)).getString("run_id");
        ok(op("next").put("run_id", runId));
        invoke(singleton("com.jarvis.tools.DurableTimer"), "change", target, null, 720L);
        JSONObject before = timer();
        ok(op("result").put("run_id", runId).put("index", 0).put("ok", true).put("detail", "Таймер запущен").put("data", before));
        ok(op("next").put("run_id", runId));
        ok(op("result").put("run_id", runId).put("index", 1).put("ok", false).put("detail", "Сбой приложения смоделирован тестом"));
        run(op("retry").put("run_id", runId).put("app", app("com.miui.notes", "Заметки")));
        check(timer().getString("id").equals(before.getString("id")) && timer().getLong("elapsed") == before.getLong("elapsed"), "retry opens real replacement app without changing timer deadline");
        check(lastRun().getJSONArray("steps").getJSONObject(1).getString("status").equals("success"), "retry updates the failed result");
        check(command("проверка повтора").getJSONArray("steps").getJSONObject(1).getJSONObject("app").getString("package").equals("com.miui.notes"), "verified replacement app is saved");
        ok(op("delete").put("id", draft.getString("id")));
        run(voice("отмени таймер"));
    }
    private void intents() throws Exception {
        invoke(singleton("com.jarvis.tools.DurableTimer"), "cancel", target);
        android.app.Activity a = screen(new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, "Москва, Красная площадь, 1"));
        waitForText(a, "Что хотите сделать?");
        waitForText(a, "Открыть в моих картах");
        check(true, "text share opens preview and map action");
        click(a, "Сохранить на потом");
        waitForText(a, "Москва, Красная площадь, 1");
        JSONArray later = ok(op("state")).getJSONArray("later");
        check(later.getJSONObject(later.length() - 1).getString("text").equals("Москва, Красная площадь, 1"), "share save button persists received text");
        click(a, "Сценарии");
        waitForText(a, "Мои сценарии");
        check(true, "later screen returns to scenarios");
        JSONObject file = ok(op("export").put("id", command("репетиция").getString("id"))).put("name", "файл с телефона");
        java.io.File dir = new java.io.File(target.getFilesDir(), "command-share"); dir.mkdirs();
        java.io.File f = new java.io.File(dir, "device-check.jarvis.json");
        try (java.io.FileOutputStream output = new java.io.FileOutputStream(f)) { output.write(file.toString().getBytes("UTF-8")); }
        Uri uri = (Uri) cls("androidx.core.content.FileProvider").getMethod("getUriForFile", Context.class, String.class, java.io.File.class).invoke(null, target, target.getPackageName() + ".files", f);
        a = screen(new Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.jarvis.command+json").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION));
        waitForText(a, "Черновик команды");
        waitForText(a, "Проверить");
        check(true, "content URI import opens editor with explicit check button");
        check(!timer().has("id") && ok(op("state")).getJSONObject("draft").getString("name").equals("файл с телефона"), "opening a real file creates draft without execution");
        click(a, "Отмена");
        check(ok(op("state")).isNull("draft"), "editor cancel removes imported draft without execution");
    }
    private void maps() throws Exception {
        foreground();
        Object places = cls("com.jarvis.app.PrefsPlaceBook").getConstructor(Context.class).newInstance(target);
        Object previous = invoke(places, "get", "home");
        invoke(places, "set", "home", "Москва, Красная площадь, 1");
        try {
            Object response = run(voice("в дорогу"));
            JSONObject steps = lastRun().getJSONArray("steps").getJSONObject(0);
            check(steps.getString("status").equals("success"), "home maps opens on physical device");
            foreground();
            Object prefs = cls("com.jarvis.app.PrefsReadyRoutines").getConstructor(Context.class).newInstance(target);
            Class<?> mode = cls("com.jarvis.core.routines.ReadyMode");
            Object travel = Enum.valueOf((Class) mode, "TRAVEL");
            Object yandex = cls("com.jarvis.core.routines.ReadyApp").getConstructor(String.class, String.class).newInstance("ru.yandex.yandexmaps", "Яндекс Карты");
            invoke(prefs, "setApp", travel, yandex);
            run(voice("в дорогу"));
            check(lastRun().getJSONArray("steps").getJSONObject(0).getString("detail").equals("Открыт поиск адреса"), "Yandex result describes address search");
            foreground();
            android.app.Activity a = screen(new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, "Санкт-Петербург, Невский проспект, 1"));
            click(a, "Открыть в моих картах");
            check("Москва, Красная площадь, 1".equals(invoke(places, "get", "home")), "one-time shared address leaves home address unchanged");
            Object google = cls("com.jarvis.core.routines.ReadyApp").getConstructor(String.class, String.class).newInstance("com.google.android.apps.maps", "Google Карты");
            invoke(prefs, "setApp", travel, google);
        } finally {
            if (previous != null) invoke(places, "set", "home", previous);
            else target.getSharedPreferences("jarvis_voice_data", 0).edit().remove("place_home").commit();
        }
    }
    private void pin() throws Exception {
        final android.app.Activity a = screen(new Intent());
        final JSONObject command = command("репетиция");
        final Method method = a.getClass().getDeclaredMethod("pin", JSONObject.class); method.setAccessible(true);
        runOnMainSync(new Runnable() { public void run() { try { method.invoke(a, command); } catch (Exception e) { throw new RuntimeException(e); } } });
        SystemClock.sleep(1000);
        evidence.put("shortcut_id", "free-" + command.getString("id"));
        check(target.getSystemService(android.content.pm.ShortcutManager.class).isRequestPinShortcutSupported(), "launcher supports pin request");
    }
    private void shortcut() throws Exception {
        String id = target.getSharedPreferences("free_device_smoke", 0).getString("command_id", "");
        if (id.isEmpty()) id = commandById("cmd-2").getString("id");
        final String commandId = id;
        commandById(id);
        ok(op("rename").put("id", id).put("name", "репетиция проверена"));
        android.content.pm.ShortcutManager manager = target.getSystemService(android.content.pm.ShortcutManager.class);
        check(manager.isRequestPinShortcutSupported(), "launcher supports pin request");
        // HyperOS shows a user confirmation sheet; an instrumentation process must not
        // pretend that the user accepted it. Verify the same stable-ID intent directly.
        screen(new Intent(Intent.ACTION_RUN).setData(Uri.parse("jarvis-command://run/" + id)));
        SystemClock.sleep(1300);
        check(lastRun().getString("command_id").equals(id) && lastRun().getString("name").equals("репетиция проверена"), "shortcut target launches renamed command by original ID");
        evidence.put("pinned", manager.getPinnedShortcuts().stream().anyMatch(s -> s.getId().equals("free-" + commandId)));
        ok(op("rename").put("id", id).put("name", "репетиция"));
        run(voice("отмени таймер"));
    }
    private void interfaces() throws Exception {
        final Object ui = singleton("com.jarvis.app.UiMode");
        final Class<?> styles = cls("com.jarvis.core.startup.UiStyle");
        final Object previous = invoke(ui, "style", target);
        try {
            for (String name : new String[] {"CLASSIC", "MODERN", "PREMIUM"}) {
                final Object style = Enum.valueOf((Class) styles, name);
                runOnMainSync(new Runnable() { public void run() { try { invoke(ui, "set", target, style); } catch (Exception e) { throw new RuntimeException(e); } } });
                android.app.Activity learning = screen(new Intent().putExtra("page", "learning"));
                waitForText(learning, "Чему я научился");
                check(learning != null,
                    name + " shared learning screen opens with its theme");
                waitForText(learning, "Изменить режим");
                waitForText(learning, "Показать примеры");
                check(true, name + " exposes learning controls and help");
                click(learning, "Сценарии");
                waitForText(learning, "Мои сценарии");
                check(true, name + " navigation reaches scenarios");
                check(find(learning.getWindow().getDecorView(), "Навыки") == null &&
                    find(learning.getWindow().getDecorView(), "Чему я научился") == null,
                    name + " scenario screen has no duplicate learning entry");
            }
        } finally {
            if (previous != null) runOnMainSync(new Runnable() { public void run() { try { invoke(ui, "set", target, previous); } catch (Exception e) { throw new RuntimeException(e); } } });
        }
    }

    private android.app.UiAutomation durationAutomation;
    private android.view.accessibility.AccessibilityNodeInfo durationNode(android.view.accessibility.AccessibilityNodeInfo node, String text, boolean editable) {
        if (node.isVisibleToUser() && (editable ? node.isEditable() : text.equalsIgnoreCase(String.valueOf(node.getText())))) {
            return android.view.accessibility.AccessibilityNodeInfo.obtain(node);
        }
        for (int i = 0; i < node.getChildCount(); i++) {
            android.view.accessibility.AccessibilityNodeInfo child = node.getChild(i);
            if (child == null) continue;
            try {
                android.view.accessibility.AccessibilityNodeInfo found = durationNode(child, text, editable);
                if (found != null) return found;
            } finally { child.recycle(); }
        }
        return null;
    }
    private android.view.accessibility.AccessibilityNodeInfo durationNode(String text, boolean editable) throws Exception {
        for (int attempt = 0; attempt < 35; attempt++) {
            android.view.accessibility.AccessibilityNodeInfo root = durationAutomation.getRootInActiveWindow();
            if (root != null) {
                try {
                    android.view.accessibility.AccessibilityNodeInfo found = durationNode(root, text, editable);
                    if (found != null) return found;
                } finally { root.recycle(); }
            }
            SystemClock.sleep(100);
        }
        throw new AssertionError("Missing duration control: " + text);
    }
    private void durationClick(String text) throws Exception {
        android.view.accessibility.AccessibilityNodeInfo node = durationNode(text, false);
        try { if (!node.performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK)) throw new AssertionError("Cannot click " + text); }
        finally { node.recycle(); }
        SystemClock.sleep(180); waitForIdleSync();
    }
    private void durationInput(String value) throws Exception {
        android.view.accessibility.AccessibilityNodeInfo node = durationNode("", true);
        try {
            Bundle b = new Bundle(); b.putCharSequence(android.view.accessibility.AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, value);
            if (!node.performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_SET_TEXT, b)) throw new AssertionError("Cannot enter duration");
        } finally { node.recycle(); }
        waitForIdleSync();
    }
    private void durationOpen(final android.app.Activity activity, final int seconds, final int[] saved) throws Exception {
        Class<?> callbackType = cls("kotlin.jvm.functions.Function1");
        final Object callback = java.lang.reflect.Proxy.newProxyInstance(target.getClassLoader(), new Class<?>[] {callbackType}, new java.lang.reflect.InvocationHandler() {
            public Object invoke(Object proxy, Method method, Object[] values) throws Throwable {
                if (method.getName().equals("invoke")) {
                    saved[0] = ((Number) values[0]).intValue();
                    return cls("kotlin.Unit").getField("INSTANCE").get(null);
                }
                if (method.getName().equals("toString")) return "Duration capture";
                if (method.getName().equals("hashCode")) return System.identityHashCode(proxy);
                return proxy == values[0];
            }
        });
        final Method method = activity.getClass().getDeclaredMethod("askDuration", String.class, int.class, callbackType);
        method.setAccessible(true);
        runOnMainSync(new Runnable() { public void run() { try { method.invoke(activity, "Длительность таймера", seconds, callback); } catch (Exception e) { throw new RuntimeException(e); } } });
        waitForIdleSync();
        android.view.accessibility.AccessibilityNodeInfo minutes = durationNode("Минуты", false);
        try { check(minutes.isChecked(), "minutes are selected whenever a duration picker opens"); }
        finally { minutes.recycle(); }
        android.view.accessibility.AccessibilityNodeInfo field = durationNode("", true);
        try { check(Math.abs(Double.parseDouble(field.getText().toString()) * 60 - seconds) < 0.000001, "saved duration opens as minutes without changing its value"); }
        finally { field.recycle(); }
    }
    private void durationUnits() throws Exception {
        durationAutomation = getUiAutomation(android.app.UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        api(op("state"));
        final Object ui = singleton("com.jarvis.app.UiMode");
        final Class<?> styles = cls("com.jarvis.core.startup.UiStyle");
        final Object previous = invoke(ui, "style", target);
        final java.io.File userStore = new java.io.File(target.getFilesDir(), "free-personal-v1.json");
        final byte[] userBefore = java.nio.file.Files.readAllBytes(userStore.toPath());
        try {
            for (String name : new String[] {"CLASSIC", "MODERN", "PREMIUM"}) {
                final Object style = Enum.valueOf((Class) styles, name);
                runOnMainSync(new Runnable() { public void run() { try { invoke(ui, "set", target, style); } catch (Exception e) { throw new RuntimeException(e); } } });
                android.app.Activity activity = screen(new Intent().putExtra("page", "learning"));
                waitForText(activity, "Чему я научился");
                int[] saved = {-1};
                durationOpen(activity, 300, saved);
                durationInput("1,5"); durationClick("Готово");
                check(saved[0] == 90, name + " accepts fractional minutes with a comma");
                durationOpen(activity, 5400, saved);
                durationClick("Секунды"); durationInput("45"); durationClick("Готово");
                check(saved[0] == 45, name + " converts seconds correctly");
                durationOpen(activity, 45, saved);
                durationClick("Часы"); durationInput("1.5"); durationClick("Готово");
                check(saved[0] == 5400, name + " converts fractional hours correctly");
                durationOpen(activity, 300, saved);
                saved[0] = -1;
                durationClick("Секунды"); durationInput("0"); durationClick("Готово");
                android.view.accessibility.AccessibilityNodeInfo error = durationNode("Укажите длительность от 1 секунды до 24 часов.", false); error.recycle();
                check(saved[0] == -1, name + " rejects zero without closing the picker");
                durationInput("86401"); durationClick("Готово");
                check(saved[0] == -1, name + " rejects a duration longer than 24 hours");
                durationInput("1.5"); durationClick("Готово");
                error = durationNode("Укажите длительность с точностью до секунды.", false); error.recycle();
                check(saved[0] == -1, name + " rejects fractional seconds");
                durationClick("Часы"); durationInput("24"); durationClick("Готово");
                check(saved[0] == 86400, name + " accepts exactly 24 hours");
                durationOpen(activity, 1, saved);
                durationClick("Готово");
                check(saved[0] == 1, name + " preserves a one-second duration when reopening in minutes");
                durationOpen(activity, 300, saved);
                saved[0] = -1; durationClick("Отмена");
                check(saved[0] == -1, name + " cancelling never saves a duration");
            }
            check(java.util.Arrays.equals(userBefore, java.nio.file.Files.readAllBytes(userStore.toPath())), "duration UI checks leave user commands and rules unchanged");
        } finally {
            if (previous != null) runOnMainSync(new Runnable() { public void run() { try { invoke(ui, "set", target, previous); } catch (Exception e) { throw new RuntimeException(e); } } });
        }
    }

    private void dialogClick(String text) throws Exception {
        android.view.accessibility.AccessibilityNodeInfo node = durationNode(text, false);
        try {
            while (!node.isClickable()) {
                android.view.accessibility.AccessibilityNodeInfo parent = node.getParent();
                if (parent == null) throw new AssertionError("No clickable parent: " + text);
                node.recycle(); node = parent;
            }
            if (!node.performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK)) throw new AssertionError("Cannot click " + text);
        } finally { node.recycle(); }
        SystemClock.sleep(250); waitForIdleSync();
    }
    private void privateCall(final android.app.Activity activity, String name, Class<?>[] types, final Object... values) throws Exception {
        final Method method = activity.getClass().getDeclaredMethod(name, types); method.setAccessible(true);
        runOnMainSync(new Runnable() { public void run() { try { method.invoke(activity, values); } catch (Exception e) { throw new RuntimeException(e); } } });
        waitForIdleSync();
    }
    private void dialogScreenshot(String name) throws Exception {
        SystemClock.sleep(450); waitForIdleSync();
        java.io.File directory = new java.io.File(target.getFilesDir(), "dialog-check-evidence"); directory.mkdirs();
        android.graphics.Bitmap bitmap = durationAutomation.takeScreenshot();
        if (bitmap == null) throw new AssertionError("Screenshot unavailable");
        try (java.io.FileOutputStream output = new java.io.FileOutputStream(new java.io.File(directory, name + ".png"))) {
            bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, output);
        } finally { bitmap.recycle(); }
    }
    private void dialogVisible(String text) throws Exception {
        android.view.accessibility.AccessibilityNodeInfo node = durationNode(text, false);
        try {
            android.graphics.Rect bounds = new android.graphics.Rect(); node.getBoundsInScreen(bounds);
            check(node.isVisibleToUser() && bounds.width() > 0 && bounds.height() > 0, text + " is visible inside the dialog");
        } finally { node.recycle(); }
    }
    private boolean dialogScroll(android.view.accessibility.AccessibilityNodeInfo node) {
        if (node.isVisibleToUser() && node.isScrollable() && node.performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_SCROLL_FORWARD)) return true;
        for (int i = 0; i < node.getChildCount(); i++) {
            android.view.accessibility.AccessibilityNodeInfo child = node.getChild(i);
            if (child == null) continue;
            try { if (dialogScroll(child)) return true; } finally { child.recycle(); }
        }
        return false;
    }
    private boolean dialogScroll() throws Exception {
        android.view.accessibility.AccessibilityNodeInfo root = durationAutomation.getRootInActiveWindow();
        if (root == null) return false;
        try { boolean result = dialogScroll(root); SystemClock.sleep(300); waitForIdleSync(); return result; }
        finally { root.recycle(); }
    }
    private void personalDialogs() throws Exception {
        durationAutomation = getUiAutomation(android.app.UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        JSONObject original = ok(op("state"));
        final Object ui = singleton("com.jarvis.app.UiMode");
        final Class<?> styles = cls("com.jarvis.core.startup.UiStyle");
        final Object previous = invoke(ui, "style", target);
        final java.io.File userStore = new java.io.File(target.getFilesDir(), "free-personal-v1.json");
        final byte[] userBefore = java.nio.file.Files.readAllBytes(userStore.toPath());
        final JSONObject study = commandById("builtin.study");
        JSONObject personal = null;
        JSONArray commands = original.getJSONArray("commands");
        for (int i = 0; i < commands.length(); i++) {
            JSONObject command = commands.getJSONObject(i);
            if (!command.getString("id").startsWith("builtin.") && command.optBoolean("active")) { personal = command; break; }
        }
        try {
            for (String name : new String[] {"CLASSIC", "MODERN", "PREMIUM"}) {
                final Object style = Enum.valueOf((Class) styles, name);
                runOnMainSync(new Runnable() { public void run() { try { invoke(ui, "set", target, style); } catch (Exception e) { throw new RuntimeException(e); } } });
                android.app.Activity activity = screen(new Intent().putExtra("page", "commands"));
                waitForText(activity, "Мои сценарии");
                privateCall(activity, "commandActions", new Class<?>[] {JSONObject.class}, study);
                dialogVisible("Настроить «" + study.getString("name") + "»");
                dialogVisible("Предпочтительная длительность");
                dialogVisible("Выбрать приложение");
                dialogScreenshot(name.toLowerCase() + "_scenario_menu");
                dialogClick("Предпочтительная длительность");
                android.view.accessibility.AccessibilityNodeInfo minutes = durationNode("Минуты", false);
                try { check(minutes.isChecked(), name + " menu opens duration with minutes selected"); } finally { minutes.recycle(); }
                durationClick("Часы"); durationInput("1,5");
                dialogVisible("Готово"); dialogVisible("Отмена");
                dialogScreenshot(name.toLowerCase() + "_duration");
                durationClick("Отмена");

                privateCall(activity, "commandActions", new Class<?>[] {JSONObject.class}, study);
                dialogClick("Выбрать приложение");
                dialogVisible("Выберите своё приложение"); dialogVisible("Отмена");
                dialogVisible("Приложения на этом телефоне");
                dialogScreenshot(name.toLowerCase() + "_apps");
                check(dialogScroll(), name + " long app list scrolls inside the dialog");
                dialogVisible("Отмена");
                durationClick("Отмена");

                if (personal != null) {
                    privateCall(activity, "askRename", new Class<?>[] {JSONObject.class}, personal);
                    dialogVisible("Новое имя"); dialogVisible("Готово");
                    durationInput("отменённое переименование"); durationClick("Отмена");
                    check(commandById(personal.getString("id")).getString("name").equals(personal.getString("name")), name + " cancelling text input keeps the scenario name");
                    privateCall(activity, "commandActions", new Class<?>[] {JSONObject.class}, personal);
                    dialogScroll();
                    dialogClick("Удалить сценарий");
                    dialogVisible("Удалить сценарий?"); dialogVisible("Удалить");
                    dialogScreenshot(name.toLowerCase() + "_confirmation");
                    durationClick("Оставить");
                    check(commandById(personal.getString("id")).getString("name").equals(personal.getString("name")), name + " deletion requires explicit confirmation");
                }
                privateCall(activity, "showLearningHelp", new Class<?>[] {});
                dialogVisible("Как работает обучение"); dialogVisible("Готово");
                check(dialogScroll(), name + " long help scrolls while the close button stays visible");
                dialogVisible("Готово");
                dialogScreenshot(name.toLowerCase() + "_help");
                durationClick("Готово");

                privateCall(activity, "navigate", new Class<?>[] {String.class}, "learning");
                click(activity, "Изменить режим");
                dialogVisible("Участие в обучении"); dialogVisible("Отмена");
                String[] modeIds = {"explicit", "suggest", "automatic", "off"};
                String[] modeTitles = {"Учи по моей просьбе", "Замечай и предлагай", "Подстраивайся сам", "Выключить обучение"};
                for (int i = 0; i < modeIds.length; i++) if (modeIds[i].equals(original.getJSONObject("learning").getString("mode"))) {
                    android.view.accessibility.AccessibilityNodeInfo selected = durationNode(modeTitles[i], false);
                    try { check(selected.isChecked(), name + " learning mode announces the current selection"); } finally { selected.recycle(); }
                }
                dialogScreenshot(name.toLowerCase() + "_learning_mode");
                durationClick("Отмена");
                JSONArray rules = original.getJSONObject("learning").getJSONArray("rules");
                if (rules.length() > 0) {
                    JSONObject rule = rules.getJSONObject(0);
                    privateCall(activity, "ruleMenu", new Class<?>[] {String.class, String.class, String.class, JSONObject.class, boolean.class},
                        rule.getString("id"), rule.getString("kind"), rule.getString("scope"), rule.getJSONObject("value"), !rule.isNull("condition"));
                    dialogVisible("Настроить навык"); dialogScreenshot(name.toLowerCase() + "_skill_menu");
                    dialogScroll(); dialogClick("Забыть навык");
                    dialogVisible("Забыть этот навык?"); durationClick("Оставить");
                    check(ok(op("state")).getJSONObject("learning").getJSONArray("rules").length() == rules.length(), name + " cancelling forget keeps the learned skill");
                }
                check(java.util.Arrays.equals(userBefore, java.nio.file.Files.readAllBytes(userStore.toPath())), name + " dialog navigation leaves all personal data unchanged");
                runOnMainSync(new Runnable() { public void run() { activity.finish(); } });
            }
        } finally {
            if (previous != null) runOnMainSync(new Runnable() { public void run() { try { invoke(ui, "set", target, previous); } catch (Exception e) { throw new RuntimeException(e); } } });
        }
    }

    private void builtinDelete() throws Exception {
        ok(op("state"));
        final Context original = target;
        final java.io.File userStore = new java.io.File(original.getFilesDir(), "free-personal-v1.json");
        final byte[] before = java.nio.file.Files.readAllBytes(userStore.toPath());
        final java.io.File directory = new java.io.File(original.getFilesDir(), "delete-mode-check-" + java.util.UUID.randomUUID());
        target = new android.content.ContextWrapper(original) {
            @Override public java.io.File getFilesDir() { return directory; }
        };
        try {
            ok(op("migrate").put("commands", new JSONArray()));
            for (String id : new String[]{"builtin.study", "builtin.travel"}) ok(op("delete").put("id", id));
            check(ok(op("state")).getJSONArray("commands").length() == 0, "both built-in modes can be deleted");
            invoke(singleton("com.jarvis.app.FreeCommands"), "api", original, op("state"));
            ok(op("migrate").put("commands", new JSONArray()));
            check(ok(op("state")).getJSONArray("commands").length() == 0, "deleted modes stay absent after disk reload and migration");
            for (String phrase : new String[]{"учеба", "я собираюсь учиться", "учиться на пять минут", "в дорогу", "дорога"}) {
                check(api(voice(phrase)).has("error"), "deleted mode cannot run by voice: " + phrase);
            }
            for (String id : new String[]{"builtin.study", "builtin.travel"}) check(api(op("start").put("id", id)).has("error"), "old shortcut is rejected: " + id);
            check(ok(op("state")).getJSONArray("runs").length() == 0, "deleted voice phrases create no executions");
        } finally { target = original; api(op("state")); }
        check(java.util.Arrays.equals(before, java.nio.file.Files.readAllBytes(userStore.toPath())), "mode deletion checks leave user commands untouched");
    }

    private void collectImages(android.view.View view, java.util.List<android.widget.ImageView> images) {
        if (view instanceof android.widget.ImageView) images.add((android.widget.ImageView) view);
        if (view instanceof android.view.ViewGroup) {
            android.view.ViewGroup group = (android.view.ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) collectImages(group.getChildAt(i), images);
        }
    }
    private android.view.View appDialogRoot() throws Exception {
        final android.view.View[] result = {null};
        runOnMainSync(new Runnable() { public void run() {
            for (android.view.View root : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
                if (find(root, "Приложения на этом телефоне") != null) result[0] = root;
            }
        } });
        if (result[0] == null) throw new AssertionError("App dialog root missing");
        return result[0];
    }
    private void waitForAppDialog() throws Exception {
        for(int attempt=0;attempt<150;attempt++) {
            try { appDialogRoot(); return; }
            catch(AssertionError notReady) { SystemClock.sleep(100); }
        }
        dialogScreenshot("app_picker_timeout");
        throw new AssertionError("App picker did not finish loading within 15 seconds");
    }
    private void verifyAppIcons(String source) throws Exception {
        waitForAppDialog();
        dialogVisible("Приложения на этом телефоне");
        final android.view.View root = appDialogRoot();
        final java.util.List<android.widget.ImageView> images = new java.util.ArrayList<>();
        runOnMainSync(new Runnable() { public void run() { collectImages(root, images); } });
        java.util.List<android.content.pm.ResolveInfo> installed = target.getPackageManager().queryIntentActivities(new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0);
        java.util.Map<String,android.content.pm.ResolveInfo> byPackage = new java.util.LinkedHashMap<>();
        for (android.content.pm.ResolveInfo app : installed) if (!byPackage.containsKey(app.activityInfo.packageName)) byPackage.put(app.activityInfo.packageName, app);
        java.util.List<android.content.pm.ResolveInfo> sorted = new java.util.ArrayList<>(byPackage.values());
        java.util.Collections.sort(sorted, new java.util.Comparator<android.content.pm.ResolveInfo>() { public int compare(android.content.pm.ResolveInfo a, android.content.pm.ResolveInfo b) {
            return a.loadLabel(target.getPackageManager()).toString().toLowerCase().compareTo(b.loadLabel(target.getPackageManager()).toString().toLowerCase());
        } });
        check(images.size() == sorted.size() && images.size() > 10, source + " every installed app row has its own image");
        Method toBitmap = cls("androidx.core.graphics.drawable.DrawableKt").getMethod("toBitmap", android.graphics.drawable.Drawable.class, int.class, int.class, android.graphics.Bitmap.Config.class);
        java.util.Set<Integer> hashes = new java.util.HashSet<>();
        int size = (int)(36 * target.getResources().getDisplayMetrics().density);
        for (int i = 0; i < sorted.size(); i++) {
            android.graphics.Bitmap expected = (android.graphics.Bitmap) toBitmap.invoke(null, sorted.get(i).loadIcon(target.getPackageManager()), size, size, android.graphics.Bitmap.Config.ARGB_8888);
            android.graphics.Bitmap actual = ((android.graphics.drawable.BitmapDrawable)images.get(i).getDrawable()).getBitmap();
            if (!expected.sameAs(actual)) throw new AssertionError(source + " wrong icon: " + sorted.get(i).activityInfo.packageName);
            int[] pixels = new int[actual.getWidth()*actual.getHeight()]; actual.getPixels(pixels,0,actual.getWidth(),0,0,actual.getWidth(),actual.getHeight());
            hashes.add(java.util.Arrays.hashCode(pixels));
        }
        check(hashes.size() > 10, source + " icons match Android and retain their original colors");
        evidence.put("apps_per_picker",sorted.size()).put("distinct_icons",hashes.size());
        evidence.put("first_app_package",sorted.get(0).activityInfo.packageName).put("first_app_label",sorted.get(0).loadLabel(target.getPackageManager()).toString());
        dialogScreenshot("icons_" + source.toLowerCase());
    }
    private void appIcons() throws Exception {
        durationAutomation = getUiAutomation(android.app.UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        ok(op("state"));
        final Object ui = singleton("com.jarvis.app.UiMode");
        final Class<?> styles = cls("com.jarvis.core.startup.UiStyle");
        final Object previous = invoke(ui, "style", target);
        final byte[] before = java.nio.file.Files.readAllBytes(new java.io.File(target.getFilesDir(),"free-personal-v1.json").toPath());
        Class<?> callbackType = cls("kotlin.jvm.functions.Function1");
        final JSONObject[] chosen = {null};
        Object callback = java.lang.reflect.Proxy.newProxyInstance(target.getClassLoader(),new Class<?>[]{callbackType},new java.lang.reflect.InvocationHandler(){
            public Object invoke(Object proxy,Method method,Object[] values)throws Throwable{
                if(method.getName().equals("invoke")){chosen[0]=(JSONObject)values[0];return cls("kotlin.Unit").getField("INSTANCE").get(null);}
                if(method.getName().equals("toString"))return "App choice capture";
                if(method.getName().equals("hashCode"))return System.identityHashCode(proxy);
                return proxy==values[0];
            }
        });
        try {
            for (String name : new String[]{"CLASSIC","MODERN","PREMIUM"}) {
                final Object style = Enum.valueOf((Class)styles,name);
                runOnMainSync(new Runnable(){public void run(){try{invoke(ui,"set",target,style);}catch(Exception e){throw new RuntimeException(e);}}});
                android.app.Activity activity = screen(new Intent().putExtra("page","learning"));
                waitForText(activity,"Чему я научился");
                privateCall(activity,"pickApp",new Class<?>[]{callbackType},callback);
                verifyAppIcons(name + "_learning");
                dialogClick(evidence.getString("first_app_label"));
                check(chosen[0]!=null && evidence.getString("first_app_package").equals(chosen[0].getString("package")), name + " selection keeps the correct app package");
                privateCall(activity,"pickApp",new Class<?>[]{callbackType},callback);
                verifyAppIcons(name + "_reopen");
                durationClick("Отмена");
                check(java.util.Arrays.equals(before,java.nio.file.Files.readAllBytes(new java.io.File(target.getFilesDir(),"free-personal-v1.json").toPath())),name + " icon picker leaves personal data unchanged");

                Intent section = new Intent().setClassName(target,"com.jarvis.app.ui.JarvisActivity").putExtra("force_modern",true).putExtra("open_section","Приложения").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
                android.app.Activity aliases = startActivitySync(section);
                waitForIdleSync(); SystemClock.sleep(700);
                waitForText(aliases,"Добавить синоним");
                click(aliases,"Добавить синоним");
                try { verifyAppIcons(name + "_synonyms"); }
                catch (Throwable failure) { dialogScreenshot("icons_" + name.toLowerCase() + "_synonyms_failure"); throw failure; }
                durationClick("Отмена");
            }
        } finally {
            if(previous!=null)runOnMainSync(new Runnable(){public void run(){try{invoke(ui,"set",target,previous);}catch(Exception e){throw new RuntimeException(e);}}});
        }
    }
    private void iconFixture() throws Exception {
        durationAutomation = getUiAutomation(android.app.UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        android.app.Activity activity = screen(new Intent().putExtra("page","learning"));
        waitForText(activity,"Чему я научился");
        Class<?> callbackType = cls("kotlin.jvm.functions.Function1");
        Object callback = java.lang.reflect.Proxy.newProxyInstance(target.getClassLoader(),new Class<?>[]{callbackType},new java.lang.reflect.InvocationHandler(){
            public Object invoke(Object proxy,Method method,Object[] values)throws Throwable{
                if(method.getName().equals("invoke"))return cls("kotlin.Unit").getField("INSTANCE").get(null);
                if(method.getName().equals("toString"))return "Fixture choice";
                if(method.getName().equals("hashCode"))return System.identityHashCode(proxy);
                return proxy==values[0];
            }
        });
        privateCall(activity,"pickApp",new Class<?>[]{callbackType},callback);
        waitForAppDialog();
        dialogVisible("Приложения на этом телефоне");
        final android.view.View root = appDialogRoot();
        final int expected = android.graphics.Color.parseColor("2".equals(args.getString("version"))?"#FF8A16":"#168AFF");
        final int[] matching = {0}, pixels = {0};
        runOnMainSync(new Runnable(){public void run(){
            android.view.View name = find(root,"Проверка обновления значка");
            if(name==null)throw new AssertionError("Freshly installed app missing from Free");
            android.view.ViewGroup row=(android.view.ViewGroup)name.getParent().getParent();
            android.graphics.Bitmap bitmap=((android.graphics.drawable.BitmapDrawable)((android.widget.ImageView)row.getChildAt(0)).getDrawable()).getBitmap();
            pixels[0]=bitmap.getWidth()*bitmap.getHeight();
            for(int y=0;y<bitmap.getHeight();y++)for(int x=0;x<bitmap.getWidth();x++)
                if(bitmap.getPixel(x,y)==expected)matching[0]++;
        }});
        evidence.put("matching_pixels",matching[0]).put("total_pixels",pixels[0]);
        check(matching[0]>pixels[0]/10,"new or updated package icon is loaded in Free version "+args.getString("version"));
        evidence.put("icon_color",String.format("#%06X",expected&0xFFFFFF));
        durationClick("Отмена");
    }
    private void uiPolish() throws Exception {
        durationAutomation = getUiAutomation(android.app.UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        Intent section = new Intent().setClassName(target,"com.jarvis.app.ui.JarvisActivity")
            .putExtra("force_modern",true).putExtra("open_section","Приложения")
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
        android.app.Activity activity=startActivitySync(section);
        waitForIdleSync();SystemClock.sleep(900);waitForText(activity,"Добавить синоним");
        click(activity,"Добавить синоним");
        waitForAppDialog();verifyAppIcons("final_synonyms");
        SystemClock.sleep(1200);dialogScroll();SystemClock.sleep(1000);durationClick("Отмена");
        final Object[] sectionScreen={null};
        runOnMainSync(new Runnable(){public void run(){try{
            java.lang.reflect.Field field=activity.getClass().getDeclaredField("screens");field.setAccessible(true);
            Object screen=((java.util.Map<?,?>)field.get(activity)).get("section");
            if(screen==null)for(Object candidate:((java.util.Map<?,?>)field.get(activity)).values())
                if(candidate.getClass().getName().equals("com.jarvis.app.ui.SectionScreen"))screen=candidate;
            sectionScreen[0]=screen;
            invoke(screen,"commandEditor",(Object)null);
        }catch(Exception failure){throw new RuntimeException(failure);}}});
        dialogVisible("Новая команда");dialogVisible("Сохранить");
        dialogScreenshot("final_command_editor");SystemClock.sleep(1200);durationClick("Отмена");
    }

    /** Real Free executor and JNI using a dedicated data directory. */
    private void learning() throws Exception {
        foreground();
        api(op("state"));
        final Context original = target;
        final java.io.File userStore=new java.io.File(original.getFilesDir(),"free-personal-v1.json");
        final byte[] userBefore=java.nio.file.Files.readAllBytes(userStore.toPath());
        final java.io.File directory = new java.io.File(target.getFilesDir(), "learning-smoke-" + java.util.UUID.randomUUID());
        check(directory.mkdirs(), "isolated learning store created");
        target = new android.content.ContextWrapper(original) {
            @Override public java.io.File getFilesDir() { return directory; }
            @Override public Context getApplicationContext() { return this; }
            @Override public android.content.SharedPreferences getSharedPreferences(String name,int mode) {
                return super.getSharedPreferences(directory.getName()+"-"+name,mode);
            }
        };
        try {
            invoke(singleton("com.jarvis.app.BrainGraph"), "invalidate");
            invoke(singleton("com.jarvis.app.BrainGraph"), "build", target);
            ok(op("migrate").put("commands", new JSONArray()));
            check(target.getPackageManager().getLaunchIntentForPackage(RECORDER) != null, "real recorder is installed");
            text("открой смоук студию");
            check(!ok(op("state")).getJSONObject("learning").isNull("pending"), "unknown personal wording asks for an app locally");
            run(op("app_choice").put("app", app(RECORDER, "Диктофон")).put("remember", true));
            JSONObject state = ok(op("state"));
            JSONArray rules = state.getJSONObject("learning").getJSONArray("rules");
            check(rules.length() == 1 && rules.getJSONObject(0).getJSONObject("value").getJSONObject("app").getString("package").equals(RECORDER), "successful real app launch teaches the alias");
            check(lastRun().getJSONArray("steps").getJSONObject(0).getString("status").equals("success"), "learning launch completed through normal tools");
            check(state.getJSONObject("learning").getInt("observation_count") == 0, "explicit learning does not duplicate passive evidence");
            final String ruleId = rules.getJSONObject(0).getString("id");
            text("открой смоук студию");
            check(lastRun().getJSONArray("steps").getJSONObject(0).getJSONObject("step").getJSONObject("app").getString("package").equals(RECORDER), "learned name executes locally on the next request");
            Object why = text("почему ты открыл диктофон");
            check(String.valueOf(invoke(why, "getReplyText")).contains("попросил"), "explanation identifies the actual saved rule");

            // Switching directories evicts the Rust cache and forces a disk restore.
            Context alternate = new android.content.ContextWrapper(original) {
                @Override public java.io.File getFilesDir() { return new java.io.File(directory, "cache-eviction"); }
            };
            invoke(singleton("com.jarvis.app.FreeCommands"), "api", alternate, op("state"));
            check(ok(op("state")).getJSONObject("learning").getJSONArray("rules").getJSONObject(0).getString("id").equals(ruleId), "rule survives a cold disk reload");
            text("открой смоук студию");
            check(lastRun().getJSONArray("steps").getJSONObject(0).getString("status").equals("success"), "restored alias executes without model or network lookup");

            foreground();
            run(op("alias_replace").put("id", ruleId).put("app", app("com.miui.notes", "Заметки")));
            rules = ok(op("state")).getJSONObject("learning").getJSONArray("rules");
            check(rules.length() == 1 && rules.getJSONObject(0).getString("id").equals(ruleId) && rules.getJSONObject(0).getLong("version") > 1, "relearning changes target and keeps the stable rule ID");
            ok(op("rule_undo").put("id", ruleId));
            check(ok(op("state")).getJSONObject("learning").getJSONArray("rules").getJSONObject(0).getJSONObject("value").getJSONObject("app").getString("package").equals(RECORDER), "undo restores the previous app");

            JSONObject ambiguous = new JSONObject().put("interaction", "ambiguous").put("session", "ambiguous").put("day", "2026-12-10").put("ambiguous", true);
            ok(op("voice").put("text", "открой смоук ошибка").put("context", ambiguous));
            JSONObject choice = ok(op("app_choice").put("app", app(RECORDER, "Диктофон")).put("source", "resolved").put("remember", true).put("context", ambiguous));
            check(choice.optBoolean("listen") && !choice.has("run_id"), "ambiguous ASR asks before a suggested app launch");
            run(voice("отмена"));
            check(ok(op("state")).getJSONObject("learning").getJSONArray("rules").length() == 1, "ambiguous ASR cannot create a learned alias");
            ok(op("voice").put("text", "забудь слово смоук студию"));
            check(ok(op("state")).getJSONObject("learning").getJSONArray("rules").length() == 0, "forget removes the alias and its evidence");
            // Demonstration uses actual timer and launcher tools, with private test preferences.
            foreground();
            text("я покажу смоук репетиция");
            text("поставь таймер на двенадцать минут");
            String timerBefore=new JSONObject(target.getSharedPreferences("jarvis_durable_timer",0).getString("state","{}")).getString("id");
            text("открой диктофон");
            ok(op("demo_finish"));
            JSONArray shown=ok(op("state")).getJSONObject("learning").getJSONObject("demonstration").getJSONArray("steps");
            check(shown.length()==2,"demonstration records the real timer and app once");
            run(op("demo_save").put("name","смоук репетиция").put("steps",shown));
            check(timerBefore.equals(new JSONObject(target.getSharedPreferences("jarvis_durable_timer",0).getString("state","{}")).getString("id")),"saving a demonstrated command starts no second timer");
            check(java.util.Arrays.equals(userBefore,java.nio.file.Files.readAllBytes(userStore.toPath())),"user personal commands remain unchanged by isolated checks");
            evidence.put("network_required", false).put("test_store", "isolated").put("next_phase", "learning_duration");
        } finally {
            target = original;
            invoke(singleton("com.jarvis.app.BrainGraph"), "invalidate");
            api(op("state"));
        }
    }

    /** Timer correction and cancellation in their own isolated, bounded device phase. */
    private void learningDuration() throws Exception {
        foreground();
        api(op("state"));
        final Context original = target;
        final java.io.File userStore = new java.io.File(original.getFilesDir(), "free-personal-v1.json");
        final byte[] userBefore = java.nio.file.Files.readAllBytes(userStore.toPath());
        final java.io.File directory = new java.io.File(target.getFilesDir(), "learning-duration-" + java.util.UUID.randomUUID());
        check(directory.mkdirs(), "isolated duration store created");
        target = new android.content.ContextWrapper(original) {
            @Override public java.io.File getFilesDir() { return directory; }
            @Override public Context getApplicationContext() { return this; }
            @Override public android.content.SharedPreferences getSharedPreferences(String name, int mode) {
                return super.getSharedPreferences(directory.getName() + "-" + name, mode);
            }
        };
        try {
            invoke(singleton("com.jarvis.app.BrainGraph"), "invalidate");
            invoke(singleton("com.jarvis.app.BrainGraph"), "build", target);
            ok(op("migrate").put("commands", new JSONArray()));
            ok(op("draft_new").put("name", "смоук репетиция"));
            JSONArray steps = new JSONArray().put(new JSONObject().put("kind", "timer").put("seconds", 720));
            JSONObject draftState = ok(op("draft_save").put("name", "смоук репетиция").put("steps", steps));
            JSONObject draft = draftState.getJSONObject("draft");
            run(op("start").put("id", draft.getString("id")).put("testing", true));
            check(command("смоук репетиция").optBoolean("active"), "timer scenario is active after successful device execution");
            text("смоук репетиция");
            String originalTimer = timer().getString("id");
            text("нет, на сорок");
            check(!timer().getString("id").equals(originalTimer), "correction replaces the actual timer token");
            check(lastRun().getJSONArray("steps").getJSONObject(0).getJSONObject("step").getInt("seconds") == 2400,
                "correction updates the scenario result to forty minutes");
            check(command("смоук репетиция").getJSONArray("steps").getJSONObject(0).getInt("seconds") == 720,
                "a correction keeps the saved duration unchanged");
            check(ok(op("state")).getJSONObject("learning").getInt("observation_count") == 1,
                "correction records one independent duration observation");
            text("отмени таймер");
            check(ok(op("state")).getJSONObject("learning").getInt("observation_count") == 0,
                "cancelling the timer retracts its positive duration evidence");
            text("открой смоук выбор");
            text("не надо");
            check(ok(op("state")).getJSONObject("learning").isNull("pending"), "spoken cancellation closes the unknown app choice");
            check(java.util.Arrays.equals(userBefore, java.nio.file.Files.readAllBytes(userStore.toPath())),
                "isolated duration checks leave user personal commands unchanged");
            evidence.put("network_required", false).put("test_store", "isolated");
        } finally {
            target = original;
            invoke(singleton("com.jarvis.app.BrainGraph"), "invalidate");
            api(op("state"));
        }
    }
}
