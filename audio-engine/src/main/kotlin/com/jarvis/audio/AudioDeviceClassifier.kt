package com.jarvis.audio

import android.bluetooth.BluetoothClass
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.content.Context
import android.media.AudioDeviceInfo
import java.util.Locale

enum class AudioDeviceKind {
    PHONE, WIRED_HEADSET, WIRED_HEADPHONES, USB_HEADSET,
    BLUETOOTH_HEADSET, SMART_SPEAKER, BLUETOOTH_SPEAKER, WATCH, OTHER
}

/** A2DP is a transport, not a device category. Use the advertised Bluetooth class as well. */
object AudioDeviceClassifier {
    fun bluetooth(name: String?, deviceClass: Int?, majorClass: Int?, audioType: Int? = null): AudioDeviceKind {
        val label = name.orEmpty().lowercase(Locale.ROOT)
        val words = label.split(Regex("[^\\p{L}\\p{N}]+")).toSet()
        if (majorClass == BluetoothClass.Device.Major.WEARABLE ||
            words.any { it in setOf("watch", "smartwatch", "band", "часы", "браслет", "amazfit") }) {
            return AudioDeviceKind.WATCH
        }
        if (words.any { it in setOf("станция", "station", "алиса") } &&
            (label.contains("yandex") || label.contains("яндекс") || words.contains("алиса") || words.contains("станция"))) {
            return AudioDeviceKind.SMART_SPEAKER
        }
        if (deviceClass == BluetoothClass.Device.AUDIO_VIDEO_LOUDSPEAKER ||
            deviceClass == BluetoothClass.Device.AUDIO_VIDEO_HIFI_AUDIO ||
            deviceClass == BluetoothClass.Device.AUDIO_VIDEO_VIDEO_DISPLAY_AND_LOUDSPEAKER ||
            audioType == AudioDeviceInfo.TYPE_BLE_SPEAKER ||
            words.any { it in setOf("speaker", "колонка", "soundbar", "boombox") }) {
            return AudioDeviceKind.BLUETOOTH_SPEAKER
        }
        if (deviceClass == BluetoothClass.Device.AUDIO_VIDEO_WEARABLE_HEADSET ||
            deviceClass == BluetoothClass.Device.AUDIO_VIDEO_HEADPHONES ||
            audioType == AudioDeviceInfo.TYPE_BLE_HEADSET ||
            listOf("airpod", "earbud", "headphone", "headset", "buds", "наушник", "гарнитур").any(label::contains)) {
            return AudioDeviceKind.BLUETOOTH_HEADSET
        }
        return AudioDeviceKind.OTHER
    }

    @android.annotation.SuppressLint("MissingPermission") // Device metadata is optional when permission is denied.
    fun bluetooth(device: BluetoothDevice): AudioDeviceKind {
        val klass = runCatching { device.bluetoothClass }.getOrNull()
        return bluetooth(runCatching { device.name }.getOrNull(), klass?.deviceClass, klass?.majorDeviceClass)
    }

    fun classify(context: Context, device: AudioDeviceInfo): AudioDeviceKind = when (device.type) {
        AudioDeviceInfo.TYPE_BUILTIN_MIC, AudioDeviceInfo.TYPE_BUILTIN_SPEAKER,
        AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> AudioDeviceKind.PHONE
        AudioDeviceInfo.TYPE_WIRED_HEADSET -> AudioDeviceKind.WIRED_HEADSET
        AudioDeviceInfo.TYPE_WIRED_HEADPHONES -> AudioDeviceKind.WIRED_HEADPHONES
        AudioDeviceInfo.TYPE_USB_HEADSET -> AudioDeviceKind.USB_HEADSET
        AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, AudioDeviceInfo.TYPE_BLUETOOTH_SCO,
        AudioDeviceInfo.TYPE_BLE_HEADSET, AudioDeviceInfo.TYPE_BLE_SPEAKER -> {
            val remote = runCatching {
                context.getSystemService(BluetoothManager::class.java)?.adapter
                    ?.bondedDevices?.firstOrNull { it.address.equals(device.address, ignoreCase = true) }
            }.getOrNull()
            val klass = runCatching { remote?.bluetoothClass }.getOrNull()
            val name = runCatching { remote?.name }.getOrNull() ?: device.productName.toString()
            bluetooth(name, klass?.deviceClass, klass?.majorDeviceClass, device.type)
        }
        else -> AudioDeviceKind.OTHER
    }

    fun isHeadphones(kind: AudioDeviceKind): Boolean = kind in setOf(
        AudioDeviceKind.WIRED_HEADSET, AudioDeviceKind.WIRED_HEADPHONES,
        AudioDeviceKind.USB_HEADSET, AudioDeviceKind.BLUETOOTH_HEADSET
    )
}
