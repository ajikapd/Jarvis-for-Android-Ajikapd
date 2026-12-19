package com.jarvis.stage3;

import android.content.Context;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioTrack;
import android.os.Looper;
import java.net.HttpURLConnection;
import java.net.URL;

/** Temporary shell/app-UID diagnostics. Never shipped with either application. */
public final class Stage3Device {
    private static Context context(String pkg) throws Exception {
        Looper.prepareMainLooper();
        Class<?> type = Class.forName("android.app.ActivityThread");
        Object thread = type.getMethod("systemMain").invoke(null);
        Context system = (Context) type.getMethod("getSystemContext").invoke(thread);
        return system.createPackageContext(pkg, Context.CONTEXT_INCLUDE_CODE | Context.CONTEXT_IGNORE_SECURITY);
    }

    public static void main(String[] args) throws Exception {
        Context app = context(args[0]);
        if ("tone".equals(args[1])) {
            int rate = 48000;
            short[] pcm = new short[rate * 4];
            for (int i = 0; i < pcm.length; i++) {
                // Known test tone with alternating 500 ms on/off envelopes.
                pcm[i] = (short) ((i / (rate / 2) % 2 == 0 ? 10000 : 0) * Math.sin(2 * Math.PI * 997 * i / rate));
            }
            AudioTrack track = new AudioTrack.Builder()
                .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
                .setAudioFormat(new AudioFormat.Builder().setSampleRate(rate).setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT).build())
                .setTransferMode(AudioTrack.MODE_STATIC).setBufferSizeInBytes(pcm.length * 2).build();
            track.write(pcm, 0, pcm.length);
            track.play();
            Thread.sleep(4300);
            track.release();
            System.out.println("test_tone samples=" + pcm.length);
        } else if ("cloud".equals(args[1])) {
            ClassLoader loader = app.getClassLoader();
            boolean pro = args[0].equals("com.jarvis.pro");
            Class<?> vaultType = loader.loadClass(pro ? "com.jarvis.app.core.KeyVault" : "com.jarvis.app.SecureKeyStore");
            Object vault = vaultType.getConstructor(Context.class).newInstance(app);
            String provider = args[2];
            String key = (String) vaultType.getMethod(pro ? "get" : "getKey", String.class).invoke(vault, provider);
            if (key == null) { System.out.println("provider=" + provider + " no_saved_key"); return; }
            String url = provider.equals("groq") ? "https://api.groq.com/openai/v1/chat/completions" : "https://api.safev.ru/v1/chat/completions";
            String model = provider.equals("groq") ? "qwen/qwen3.8-27b" : "limu-ai-1.0";
            String body = "{\"model\":\"" + model + "\",\"messages\":[{\"role\":\"user\",\"content\":\"Reply OK\"}],\"max_tokens\":512,\"stream\":true}";
            long at = System.currentTimeMillis();
            if (pro) {
                Class<?> transportType = loader.loadClass("com.jarvis.app.core.CloudCheck");
                Object instance = transportType.getField("INSTANCE").get(null);
                Object verdict = transportType.getMethod("generationCheck", String.class, String.class).invoke(instance, provider, key);
                boolean ok = (Boolean) verdict.getClass().getMethod("getOk").invoke(verdict);
                System.out.println("provider=" + provider + " generation_ok=" + ok + " ms=" + (System.currentTimeMillis() - at));
            } else {
                Class<?> transportType = loader.loadClass("com.jarvis.brain.aiprovider.UrlConnectionCloudLlmTransport");
                Object transport = transportType.getConstructor().newInstance();
                java.util.Map<String, String> headers = new java.util.HashMap<>();
                headers.put("Authorization", "Bearer " + key);
                Object result = transportType.getMethod("postJson", String.class, java.util.Map.class, String.class, int.class, int.class)
                    .invoke(transport, url, headers, body, 7000, 12000);
                int status = ((Number) result.getClass().getMethod("getCode").invoke(result)).intValue();
                System.out.println("provider=" + provider + " status=" + status + " ms=" + (System.currentTimeMillis() - at));
            }
        } else if ("network".equals(args[1])) {
            for (String url : new String[]{"https://api.groq.com/openai/v1/models", "https://api.safev.ru/v1/models"}) {
                long at = System.currentTimeMillis();
                HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
                c.setConnectTimeout(5000); c.setReadTimeout(5000);
                try { System.out.println("host=" + new URL(url).getHost() + " status=" + c.getResponseCode() + " proxy=" + c.usingProxy()); }
                catch (Exception e) { System.out.println("host=" + new URL(url).getHost() + " error=" + e.getClass().getSimpleName()); }
                finally { c.disconnect(); }
            }
        }
    }
}
