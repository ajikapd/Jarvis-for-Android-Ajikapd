package com.jarvis.audio

import android.bluetooth.BluetoothClass
import android.media.AudioDeviceInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AudioDeviceClassifierTest {
    @Test fun headphonesRecognizedByClass() {
        assertEquals(AudioDeviceKind.BLUETOOTH_HEADSET, AudioDeviceClassifier.bluetooth(
            "WH-1000XM4", BluetoothClass.Device.AUDIO_VIDEO_HEADPHONES, BluetoothClass.Device.Major.AUDIO_VIDEO,
            AudioDeviceInfo.TYPE_BLUETOOTH_A2DP
        ))
    }

    @Test fun earbudsRecognizedWithoutBluetoothPermission() {
        assertEquals(AudioDeviceKind.BLUETOOTH_HEADSET, AudioDeviceClassifier.bluetooth(
            "Redmi Buds 5", null, null, AudioDeviceInfo.TYPE_BLUETOOTH_SCO
        ))
    }

    @Test fun yandexStationNeverSelectedForListening() {
        for (name in listOf("Яндекс.Станция Макс", "Yandex Station Max", "Станция Мини")) {
            val kind = AudioDeviceClassifier.bluetooth(name, null, null, AudioDeviceInfo.TYPE_BLUETOOTH_SCO)
            assertEquals(AudioDeviceKind.SMART_SPEAKER, kind)
            assertFalse(AudioDeviceClassifier.isHeadphones(kind))
        }
    }

    @Test fun loudspeakerEvenWhenItHasHandsfreeAudio() {
        val kind = AudioDeviceClassifier.bluetooth(
            "JBL Flip", BluetoothClass.Device.AUDIO_VIDEO_LOUDSPEAKER, BluetoothClass.Device.Major.AUDIO_VIDEO,
            AudioDeviceInfo.TYPE_BLUETOOTH_SCO
        )
        assertEquals(AudioDeviceKind.BLUETOOTH_SPEAKER, kind)
        assertFalse(AudioDeviceClassifier.isHeadphones(kind))
    }

    @Test fun wearableTakesPrecedenceOverAudioProfile() {
        val kind = AudioDeviceClassifier.bluetooth(
            "Galaxy Watch", BluetoothClass.Device.WEARABLE_WRIST_WATCH, BluetoothClass.Device.Major.WEARABLE,
            AudioDeviceInfo.TYPE_BLE_HEADSET
        )
        assertEquals(AudioDeviceKind.WATCH, kind)
        assertFalse(AudioDeviceClassifier.isHeadphones(kind))
    }

    @Test fun unknownA2dpDeviceIsNotAssumedToBeHeadphones() {
        assertEquals(AudioDeviceKind.OTHER, AudioDeviceClassifier.bluetooth(
            "Unknown", null, null, AudioDeviceInfo.TYPE_BLUETOOTH_A2DP
        ))
    }

    @Test fun leAudioHeadphonesAndSpeakersAreDifferent() {
        assertTrue(AudioDeviceClassifier.isHeadphones(AudioDeviceClassifier.bluetooth(
            null, null, null, AudioDeviceInfo.TYPE_BLE_HEADSET
        )))
        assertFalse(AudioDeviceClassifier.isHeadphones(AudioDeviceClassifier.bluetooth(
            null, null, null, AudioDeviceInfo.TYPE_BLE_SPEAKER
        )))
    }
}
