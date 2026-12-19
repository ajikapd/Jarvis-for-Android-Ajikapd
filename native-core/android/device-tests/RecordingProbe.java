package com.jarvis.stage3;

import android.app.Activity;
import android.app.Service;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.content.Intent;
import android.content.Context;
import android.media.AudioManager;
import android.media.AudioRecordingConfiguration;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.util.Log;
import java.util.List;

/** External diagnostic APK: public recording API only, no recording or routing permission. */
public class RecordingProbe extends Activity {
    /** Read-only alternative for an existing debuggable APK; runs as its ordinary app UID. */
    public static void main(String[] args) throws Exception {
        Looper.prepareMainLooper();
        Class<?> thread = Class.forName("android.app.ActivityThread");
        Object instance = thread.getMethod("systemMain").invoke(null);
        Context system = (Context) thread.getMethod("getSystemContext").invoke(instance);
        Context app = system.createPackageContext(args[0], 0);
        AudioManager audio = app.getSystemService(AudioManager.class);
        AudioManager.AudioRecordingCallback callback = new AudioManager.AudioRecordingCallback() {
            @Override public void onRecordingConfigChanged(List<AudioRecordingConfiguration> configs) {
                System.out.println("callback " + describe(configs));
            }
        };
        audio.registerAudioRecordingCallback(callback, new Handler(Looper.getMainLooper()));
        System.out.println("startup " + describe(audio.getActiveRecordingConfigurations()));
        new Handler(Looper.getMainLooper()).postDelayed(() -> {
            audio.unregisterAudioRecordingCallback(callback);
            System.exit(0);
        }, Long.parseLong(args[1]));
        Looper.loop();
    }

    private static String describe(List<AudioRecordingConfiguration> configs) {
        StringBuilder line = new StringBuilder("count=" + configs.size());
        for (AudioRecordingConfiguration c : configs) {
            line.append(" [session=").append(c.getClientAudioSessionId())
                .append(" source=").append(c.getClientAudioSource())
                .append(" silenced=").append(c.isClientSilenced()).append("]");
        }
        return line.toString();
    }
    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        startForegroundService(new Intent(this, Monitor.class));
        finish();
    }

    public static class Monitor extends Service {
        private AudioManager audio;
        private final AudioManager.AudioRecordingCallback callback = new AudioManager.AudioRecordingCallback() {
            @Override public void onRecordingConfigChanged(List<AudioRecordingConfiguration> configs) {
                snapshot("callback", configs);
            }
        };
        private void snapshot(String reason, List<AudioRecordingConfiguration> configs) {
            StringBuilder line = new StringBuilder(reason + " count=" + configs.size());
            for (AudioRecordingConfiguration c : configs) {
                line.append(" [session=").append(c.getClientAudioSessionId())
                    .append(" source=").append(c.getClientAudioSource())
                    .append(" silenced=").append(c.isClientSilenced()).append("]");
            }
            Log.i("Jarvis.RecordingProbe", line.toString());
        }
        @Override public void onCreate() {
            super.onCreate();
            NotificationManager nm = getSystemService(NotificationManager.class);
            nm.createNotificationChannel(new NotificationChannel("probe", "Stage 3 recording diagnostics", 2));
            startForeground(1, new Notification.Builder(this, "probe").setContentTitle("Stage 3 public recording probe")
                .setSmallIcon(android.R.drawable.ic_btn_speak_now).build());
            audio = getSystemService(AudioManager.class);
            audio.registerAudioRecordingCallback(callback, new Handler(Looper.getMainLooper()));
            snapshot("startup", audio.getActiveRecordingConfigurations());
        }
        @Override public void onDestroy() { audio.unregisterAudioRecordingCallback(callback); super.onDestroy(); }
        @Override public IBinder onBind(Intent intent) { return null; }
    }
}
