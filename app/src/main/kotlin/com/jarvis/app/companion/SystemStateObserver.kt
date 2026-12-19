package com.jarvis.app.companion

import android.bluetooth.BluetoothDevice
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioManager
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import com.jarvis.audio.AudioDeviceClassifier
import com.jarvis.core.companion.ObservationSource
import com.jarvis.core.companion.ObservationType
import com.jarvis.core.companion.PhoneContextBus
import com.jarvis.core.companion.PhoneObservation
import com.jarvis.core.companion.Sensitivity

/**
 * Дешёвый наблюдатель системных broadcast'ов → [PhoneContextBus].
 * Без LLM, без autonomy. Stage 2 vertical slice.
 */
class SystemStateObserver(private val appContext: Context) {

    @Volatile
    private var registered = false
    private val audioManager = appContext.getSystemService(AudioManager::class.java)
    private var headphonesConnected = false

    private val audioCallback = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(addedDevices: Array<out AudioDeviceInfo>) = refreshHeadphones()
        override fun onAudioDevicesRemoved(removedDevices: Array<out AudioDeviceInfo>) = refreshHeadphones()
    }

    private fun refreshHeadphones(startup: Boolean = false) {
        if (!registered) return
        val outputs = audioManager?.getDevices(AudioManager.GET_DEVICES_OUTPUTS).orEmpty()
        val connected = outputs.any { AudioDeviceClassifier.isHeadphones(AudioDeviceClassifier.classify(appContext, it)) }
        if (connected == headphonesConnected) return
        headphonesConnected = connected
        emit(
            if (connected) ObservationType.HEADPHONES_CONNECTED else ObservationType.HEADPHONES_DISCONNECTED,
            summary = if (connected) "Наушники подключены" else "Наушники отключены",
            entities = if (startup) mapOf(STARTUP to "true") else emptyMap(),
        )
    }

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent == null) return
            when (intent.action) {
                Intent.ACTION_SCREEN_ON -> emit(
                    ObservationType.SCREEN_ON,
                    summary = "Экран включён",
                )
                Intent.ACTION_SCREEN_OFF -> emit(
                    ObservationType.SCREEN_OFF,
                    summary = "Экран выключен",
                )
                Intent.ACTION_USER_PRESENT -> emit(
                    ObservationType.DEVICE_UNLOCKED,
                    summary = "Устройство разблокировано",
                )
                Intent.ACTION_POWER_CONNECTED -> emit(
                    ObservationType.CHARGER_CONNECTED,
                    summary = "Зарядка подключена",
                    entities = mapOf("charging" to "true"),
                )
                Intent.ACTION_POWER_DISCONNECTED -> emit(
                    ObservationType.CHARGER_DISCONNECTED,
                    summary = "Зарядка отключена",
                    entities = mapOf("charging" to "false"),
                )
                Intent.ACTION_BATTERY_CHANGED -> {
                    val level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
                    val scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, 100).coerceAtLeast(1)
                    val pct = if (level >= 0) (level * 100) / scale else null
                    val status = intent.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
                    val charging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
                        status == BatteryManager.BATTERY_STATUS_FULL
                    emit(
                        ObservationType.BATTERY_CHANGED,
                        summary = pct?.let { "Батарея $it%" } ?: "Батарея изменилась",
                        entities = buildMap {
                            if (pct != null) put("percent", pct.toString())
                            put("charging", charging.toString())
                        },
                    )
                }
                ConnectivityManager.CONNECTIVITY_ACTION -> {
                    val net = currentNetworkLabel()
                    emit(
                        ObservationType.NETWORK_CHANGED,
                        summary = "Сеть: $net",
                        entities = mapOf("network" to net),
                    )
                }
            }
        }
    }

    /**
     * Эти сообщения шлёт процесс Bluetooth, а не система, поэтому закрытому приёмнику они
     * не приходят. Подделать их нельзя: действия защищены, отправить может только Bluetooth.
     */
    private val bluetoothReceiver = object : BroadcastReceiver() {
        @Suppress("DEPRECATION")
        override fun onReceive(context: Context?, intent: Intent?) {
            val device = intent?.getParcelableExtra<BluetoothDevice>(BluetoothDevice.EXTRA_DEVICE) ?: return
            val kind = AudioDeviceClassifier.bluetooth(device)
            Log.d(TAG, "Bluetooth ${intent.action}: $kind")
            refreshHeadphones()
        }
    }

    fun start() {
        if (registered) return
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_ON)
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_USER_PRESENT)
            addAction(Intent.ACTION_POWER_CONNECTED)
            addAction(Intent.ACTION_POWER_DISCONNECTED)
            addAction(Intent.ACTION_BATTERY_CHANGED)
            @Suppress("DEPRECATION")
            addAction(ConnectivityManager.CONNECTIVITY_ACTION)
        }
        val bluetoothFilter = IntentFilter().apply {
            addAction(BLUETOOTH_A2DP_STATE)
            addAction(BLUETOOTH_HEADSET_STATE)
            addAction(BluetoothDevice.ACTION_ACL_CONNECTED)
            addAction(BluetoothDevice.ACTION_ACL_DISCONNECTED)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            appContext.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
            appContext.registerReceiver(bluetoothReceiver, bluetoothFilter, Context.RECEIVER_EXPORTED)
        } else {
            @Suppress("UnspecifiedRegisterReceiverFlag")
            appContext.registerReceiver(receiver, filter)
            @Suppress("UnspecifiedRegisterReceiverFlag")
            appContext.registerReceiver(bluetoothReceiver, bluetoothFilter)
        }
        registered = true
        // Начальный снимок
        seedInitialState()
        audioManager?.registerAudioDeviceCallback(audioCallback, Handler(Looper.getMainLooper()))
        Log.i(TAG, "SystemStateObserver started")
    }

    fun stop() {
        if (!registered) return
        runCatching { appContext.unregisterReceiver(receiver) }
        runCatching { appContext.unregisterReceiver(bluetoothReceiver) }
        runCatching { audioManager?.unregisterAudioDeviceCallback(audioCallback) }
        headphonesConnected = false
        registered = false
        Log.i(TAG, "SystemStateObserver stopped")
    }

    private fun seedInitialState() {
        val bm = appContext.getSystemService(Context.BATTERY_SERVICE) as? BatteryManager
        val pct = bm?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
        val charging = bm?.isCharging == true
        if (pct != null && pct >= 0) {
            emit(
                ObservationType.BATTERY_CHANGED,
                summary = "Батарея $pct% (старт)",
                entities = mapOf(
                    "percent" to pct.toString(),
                    "charging" to charging.toString(),
                ),
            )
        }
        refreshHeadphones(startup = true)
        val net = currentNetworkLabel()
        emit(
            ObservationType.NETWORK_CHANGED,
            summary = "Сеть: $net (старт)",
            entities = mapOf("network" to net),
        )
    }

    private fun currentNetworkLabel(): String {
        val cm = appContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return "unknown"
        val network = cm.activeNetwork ?: return "offline"
        val caps = cm.getNetworkCapabilities(network) ?: return "unknown"
        return when {
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_BLUETOOTH) -> "bluetooth"
            else -> "other"
        }
    }

    private fun emit(
        type: ObservationType,
        summary: String,
        entities: Map<String, String> = emptyMap(),
    ) {
        PhoneContextBus.publish(
            PhoneObservation(
                source = ObservationSource.SYSTEM_BROADCAST,
                type = type,
                summary = summary,
                entities = entities,
                sensitivity = Sensitivity.PUBLIC,
                confidence = 1f,
            ),
        )
        Log.d(TAG, "obs ${type.name}: $summary")
    }

    companion object {
        private const val TAG = "Jarvis.Companion"
        private const val STARTUP = "startup"
        private const val BLUETOOTH_A2DP_STATE = "android.bluetooth.a2dp.profile.action.CONNECTION_STATE_CHANGED"
        private const val BLUETOOTH_HEADSET_STATE = "android.bluetooth.headset.profile.action.CONNECTION_STATE_CHANGED"
        @Volatile
        private var instance: SystemStateObserver? = null

        fun ensureStarted(context: Context): SystemStateObserver {
            val existing = instance
            if (existing != null) {
                existing.start()
                return existing
            }
            return synchronized(this) {
                instance ?: SystemStateObserver(context.applicationContext).also {
                    instance = it
                    it.start()
                }
            }
        }
    }
}
