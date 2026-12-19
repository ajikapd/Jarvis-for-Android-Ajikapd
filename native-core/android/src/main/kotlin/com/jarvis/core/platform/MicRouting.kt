package com.jarvis.core.platform

import android.bluetooth.BluetoothClass
import android.bluetooth.BluetoothManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Handler
import android.os.Build
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import java.util.Locale
import org.json.JSONObject

/**
 * Android-only bridge for the Rust capture. No AudioRecord and no second listener.
 * Select an input for AAudio. A Bluetooth output is only a routing candidate:
 * capture is confirmed exclusively by AAudio's actual input port.
 */
@Suppress("DEPRECATION")
class MicRouting(context: Context, private val update: (Int, Int, Boolean) -> Unit) {
    private val app = context.applicationContext
    private val audio = requireNotNull(app.getSystemService(AudioManager::class.java))
    private val handler = Handler(Looper.getMainLooper())
    private var active = false
    private var recordingSuspended = false
    private var captureReady = false
    private var lastPhone: Int? = null
    private var lastDevice: Int? = null
    private var lastInventory = ""
    private var lastBluetooth = false
    private var lastReason = "start"
    private var bluetoothTarget: Int? = null
    private var blockedTarget: Int? = null
    private var bluetoothDeadline = 0L
    private var bluetoothConfirmed = false
    private var selectedCommunication = false
    private var startedSco = false
    private var previousMode: Int? = null
    private var receiverRegistered = false
    private val scoReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = refresh("sco_state")
    }
    private val callback = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(devices: Array<out AudioDeviceInfo>) = refresh("device_added")
        override fun onAudioDevicesRemoved(devices: Array<out AudioDeviceInfo>) = refresh("device_removed")
    }
    private val poll = object : Runnable {
        override fun run() {
            refresh("inventory_poll")
            synchronized(this@MicRouting) {
                if (active) handler.postDelayed(this, 1500)
            }
        }
    }

    @Synchronized fun start() {
        if (active) return
        active = true
        captureReady = false
        runCatching { audio.registerAudioDeviceCallback(callback, handler) }
            .onFailure { Log.w(TAG, "device callback", it) }
        runCatching {
            val filter = IntentFilter(AudioManager.ACTION_SCO_AUDIO_STATE_UPDATED)
            if (Build.VERSION.SDK_INT >= 33) app.registerReceiver(scoReceiver, filter, Context.RECEIVER_NOT_EXPORTED)
            else app.registerReceiver(scoReceiver, filter)
            receiverRegistered = true
        }.onFailure { Log.w(TAG, "SCO callback: ${it.javaClass.simpleName}") }
        refresh("start")
        handler.postDelayed(poll, 1500)
    }

    @Synchronized fun stop() {
        if (!active) return
        active = false
        captureReady = false
        handler.removeCallbacks(poll)
        runCatching { audio.unregisterAudioDeviceCallback(callback) }
        if (receiverRegistered) runCatching { app.unregisterReceiver(scoReceiver) }
        receiverRegistered = false
        releaseBluetooth()
        blockedTarget = null
        lastPhone = null
        lastDevice = null
        lastInventory = ""
        lastBluetooth = false
    }

    @Synchronized fun suspendForRecording(suspended: Boolean) {
        recordingSuspended = suspended
        if (suspended) {
            captureReady = false
            releaseBluetooth()
        } else if (active) refresh("external_recording_finished")
    }

    private fun kind(d: AudioDeviceInfo): Kind = classifyDevice(app, d)

    companion object {
        private const val TAG = "Jarvis.MicRouting"

        fun logFixedTestPhrase(attemptId: Long, text: String) {
            val label = when (text.trim()) {
                "включи фонарик" -> "flashlight_on"
                "который час" -> "time"
                "какая погода" -> "weather"
                else -> "no_fixed_phrase_match"
            }
            Log.i(TAG, "voice_test attempt_id=$attemptId fixed_phrase=$label mono_ms=${SystemClock.elapsedRealtime()}")
        }

        /** Port capability, independent of device names, pairing and playback profiles. */
        data class Port(val id: Int, val type: Int, val source: Boolean)

        fun inputKind(port: Port?): String = when {
            port == null || !port.source || port.id == 0 -> "unknown"
            port.type == AudioDeviceInfo.TYPE_BUILTIN_MIC -> "phone"
            port.type in setOf(AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_USB_HEADSET,
                AudioDeviceInfo.TYPE_USB_DEVICE) -> "wired"
            port.type in setOf(AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET) -> "bluetooth"
            else -> "unknown"
        }

        fun selectInput(ports: List<Port>, allowBluetooth: Boolean = true): Port? =
            ports.firstOrNull { inputKind(it) == "wired" }
                ?: ports.firstOrNull { allowBluetooth && inputKind(it) == "bluetooth" }
                ?: ports.firstOrNull { inputKind(it) == "phone" }

        fun classifyDevice(app: Context, d: AudioDeviceInfo): Kind = when (d.type) {
        AudioDeviceInfo.TYPE_BUILTIN_MIC -> Kind.PHONE
        AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_USB_HEADSET -> Kind.WIRED_HEADSET
        AudioDeviceInfo.TYPE_WIRED_HEADPHONES -> Kind.WIRED_HEADPHONES
        AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, AudioDeviceInfo.TYPE_BLUETOOTH_SCO,
        AudioDeviceInfo.TYPE_BLE_HEADSET, AudioDeviceInfo.TYPE_BLE_SPEAKER -> {
            // Device names are a supplement; prefer Bluetooth class and the actual audio port.
            val remote = runCatching {
                app.getSystemService(BluetoothManager::class.java)?.adapter?.bondedDevices
                    ?.firstOrNull { d.address.isNotBlank() && it.address.equals(d.address, true) }
            }.getOrNull()
            val klass = runCatching { remote?.bluetoothClass }.getOrNull()
            val name = runCatching { remote?.name }.getOrNull() ?: d.productName.toString()
            classifyBluetooth(name, klass?.deviceClass, klass?.majorDeviceClass, d.type)
        }
        else -> Kind.OTHER
        }

        fun isHeadphones(app: Context, d: AudioDeviceInfo): Boolean =
            classifyDevice(app, d) in setOf(Kind.WIRED_HEADSET, Kind.WIRED_HEADPHONES, Kind.HEADSET)

        fun classifyBluetooth(name: String, deviceClass: Int?, major: Int?, type: Int): Kind {
            val label = name.lowercase(Locale.ROOT)
            val words = label.split(Regex("[^\\p{L}\\p{N}]+")).toSet()
            if (major == BluetoothClass.Device.Major.WEARABLE ||
                words.any { it in setOf("watch", "smartwatch", "band", "часы", "браслет", "amazfit") }) return Kind.WATCH
            if (label.contains("яндекс") || label.contains("yandex") || label.contains("алиса") ||
                label.contains("станция")) return Kind.SMART_SPEAKER
            if (type == AudioDeviceInfo.TYPE_BLE_SPEAKER ||
                deviceClass == BluetoothClass.Device.AUDIO_VIDEO_LOUDSPEAKER ||
                deviceClass == BluetoothClass.Device.AUDIO_VIDEO_HIFI_AUDIO ||
                words.any { it in setOf("speaker", "колонка", "soundbar", "boombox", "flip", "charge") }) return Kind.SPEAKER
            if (type == AudioDeviceInfo.TYPE_BLE_HEADSET ||
                deviceClass == BluetoothClass.Device.AUDIO_VIDEO_WEARABLE_HEADSET ||
                deviceClass == BluetoothClass.Device.AUDIO_VIDEO_HEADPHONES ||
                listOf("airpod", "earbud", "headphone", "headset", "buds", "наушник", "гарнитур").any(label::contains)) return Kind.HEADSET
            // A2DP/SCO alone does not imply headphones (cars, watches, speakers).
            return Kind.OTHER
        }
    }

    private fun AudioDeviceInfo.port() = Port(id, type, isSource)

    /** Called for every Rust route snapshot, including the snapshot attached to a voice attempt. */
    fun captured(json: String) {
        handler.post {
            synchronized(this) {
                if (!active || recordingSuspended) return@post
                val event = runCatching { JSONObject(json) }.getOrNull() ?: return@post
                // Model loading precedes AAudio capture at cold start. Don't spend the
                // Bluetooth timeout (or hold communication mode) before capture exists.
                if (!captureReady) {
                    captureReady = true
                    refresh("capture_ready")
                }
                val inputs = runCatching { audio.getDevices(AudioManager.GET_DEVICES_INPUTS).map { it.port() } }
                    .getOrDefault(emptyList())
                val actualKind = inputKind(inputs.firstOrNull { it.id == event.optInt("actual") })
                event.put("requested_kind", inputKind(inputs.firstOrNull { it.id == event.optInt("requested") }))
                    .put("actual_kind", actualKind)
                    .put("android_reason", lastReason)
                    .put("android_mono_ms", SystemClock.elapsedRealtime())
                    .put("bluetooth_capture", actualKind == "bluetooth")
                Log.i(TAG, event.toString())
                // An accepted communication-device request, A2DP connection, or zero port ID
                // is never evidence that the headset microphone is being captured.
                if (lastBluetooth && event.optInt("requested") == lastDevice) {
                    bluetoothConfirmed = actualKind == "bluetooth"
                    if (actualKind in setOf("phone", "wired") && SystemClock.elapsedRealtime() >= bluetoothDeadline) {
                        blockedTarget = bluetoothTarget ?: lastDevice
                        releaseBluetooth()
                        refresh("bluetooth_actual_input_mismatch")
                    }
                }
            }
        }
    }

    private fun releaseBluetooth() {
        if (selectedCommunication && Build.VERSION.SDK_INT >= 31) runCatching {
            if (audio.communicationDevice?.id == bluetoothTarget) audio.clearCommunicationDevice()
        }
        if (startedSco) runCatching { audio.stopBluetoothSco(); audio.isBluetoothScoOn = false }
        previousMode?.let { old ->
            runCatching { if (audio.mode == AudioManager.MODE_IN_COMMUNICATION) audio.mode = old }
        }
        selectedCommunication = false
        startedSco = false
        previousMode = null
        bluetoothTarget = null
        bluetoothDeadline = 0L
        bluetoothConfirmed = false
    }

    @Synchronized private fun refresh(trigger: String) {
        if (!active || recordingSuspended) return
        runCatching {
            val inputs = audio.getDevices(AudioManager.GET_DEVICES_INPUTS).filter { it.isSource }
            val outputs = audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS).filter { it.isSink }
            val kinds = (inputs + outputs).associate { it.id to kind(it) }
            val inventory = kinds.entries.sortedBy { it.key }.joinToString { "${it.key}:${it.value}" }
            if (inventory != lastInventory) {
                lastInventory = inventory
                Log.i(TAG, "audio inventory: $inventory")
            }
            val ports = inputs.map { it.port() }
            val phone = ports.firstOrNull { inputKind(it) == "phone" }?.id ?: 0
            val wired = ports.any { inputKind(it) == "wired" }
            val candidates = if (Build.VERSION.SDK_INT >= 31) {
                runCatching { audio.availableCommunicationDevices }.getOrDefault(emptyList())
            } else outputs
            val target = candidates.firstOrNull {
                it.type in setOf(AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET) &&
                    kind(it) !in setOf(Kind.WATCH, Kind.SPEAKER, Kind.SMART_SPEAKER)
            }
            if (blockedTarget != null && (inputs + candidates).none { it.id == blockedTarget }) blockedTarget = null
            var reason = trigger
            if (bluetoothConfirmed && ports.none { inputKind(it) == "bluetooth" }) {
                blockedTarget = bluetoothTarget ?: lastDevice
                releaseBluetooth()
                reason = "bluetooth_input_removed"
            }
            if (wired || target?.id != bluetoothTarget || audio.mode == AudioManager.MODE_IN_CALL) {
                releaseBluetooth()
            }
            if (captureReady && !wired && target != null && target.id != blockedTarget && bluetoothTarget == null &&
                audio.mode != AudioManager.MODE_IN_CALL) {
                bluetoothTarget = target.id
                bluetoothDeadline = SystemClock.elapsedRealtime() + 5_000
                val accepted = runCatching {
                    val mode = audio.mode
                    if (mode != AudioManager.MODE_IN_COMMUNICATION) {
                        previousMode = mode
                        audio.mode = AudioManager.MODE_IN_COMMUNICATION
                    }
                    if (Build.VERSION.SDK_INT >= 31) {
                        if (audio.communicationDevice?.id != target.id) {
                            selectedCommunication = audio.setCommunicationDevice(target)
                            selectedCommunication
                        } else true
                    } else {
                        startedSco = true
                        audio.startBluetoothSco()
                        audio.isBluetoothScoOn = true
                        true
                    }
                }.onFailure { Log.w(TAG, "Bluetooth request: ${it.javaClass.simpleName}") }.getOrDefault(false)
                Log.i(TAG, "Bluetooth routing request target=${target.id} accepted=$accepted capture_confirmed=false mono_ms=${SystemClock.elapsedRealtime()}")
                if (!accepted) {
                    blockedTarget = target.id
                    releaseBluetooth()
                    reason = "bluetooth_request_failed"
                }
            }
            if ((bluetoothTarget != null || lastBluetooth) && bluetoothDeadline != 0L &&
                !bluetoothConfirmed && SystemClock.elapsedRealtime() >= bluetoothDeadline) {
                blockedTarget = bluetoothTarget ?: lastDevice
                releaseBluetooth()
                reason = "bluetooth_capture_timeout"
            }
            val selected = selectInput(ports, allowBluetooth = captureReady && blockedTarget == null && audio.mode != AudioManager.MODE_IN_CALL)
            val device = selected?.id ?: phone
            val bt = inputKind(selected) == "bluetooth"
            if (bt && bluetoothDeadline == 0L) bluetoothDeadline = SystemClock.elapsedRealtime() + 5_000
            if (device != lastDevice || phone != lastPhone || bt != lastBluetooth) {
                update(device, phone, bt)
                lastDevice = device
                lastPhone = phone
                lastBluetooth = bt
                lastReason = reason
                Log.i(TAG, "requested mic=$device kind=${inputKind(selected)} phone=$phone reason=$reason mono_ms=${SystemClock.elapsedRealtime()}")
            }
        }.onFailure { Log.w(TAG, "audio route update failed: ${it.javaClass.simpleName}") }
    }

    enum class Kind { PHONE, WIRED_HEADSET, WIRED_HEADPHONES, HEADSET, SMART_SPEAKER, SPEAKER, WATCH, OTHER }

}
