package com.jarvis.core.platform

import android.bluetooth.BluetoothClass
import android.media.AudioDeviceInfo
import com.jarvis.core.platform.MicRouting.Kind

/** JVM smoke test: Android constants are inlined; the classifier has no platform calls. */
fun main() {
    val a2dp = AudioDeviceInfo.TYPE_BLUETOOTH_A2DP
    val sco = AudioDeviceInfo.TYPE_BLUETOOTH_SCO
    fun kind(name: String, type: Int = a2dp, deviceClass: Int? = null, major: Int? = null) =
        MicRouting.classifyBluetooth(name, deviceClass, major, type)
    check(kind("Redmi Buds 5") == Kind.HEADSET)
    check(kind("WH-1000XM5", sco, BluetoothClass.Device.AUDIO_VIDEO_HEADPHONES) == Kind.HEADSET)
    check(kind("Яндекс Станция Макс", sco) == Kind.SMART_SPEAKER)
    check(kind("JBL Flip 6", sco) == Kind.SPEAKER)
    check(kind("Unknown", a2dp, BluetoothClass.Device.AUDIO_VIDEO_LOUDSPEAKER) == Kind.SPEAKER)
    check(kind("Galaxy Watch", sco) == Kind.WATCH)
    check(kind("Unknown", sco, major = BluetoothClass.Device.Major.WEARABLE) == Kind.WATCH)
    check(kind("Unknown", AudioDeviceInfo.TYPE_BLE_HEADSET) == Kind.HEADSET)
    check(kind("Unknown", AudioDeviceInfo.TYPE_BLE_SPEAKER) == Kind.SPEAKER)
    check(kind("Car audio", sco) == Kind.OTHER)
    check(kind("Unknown", a2dp) == Kind.OTHER)
    val phone = MicRouting.Companion.Port(2, AudioDeviceInfo.TYPE_BUILTIN_MIC, true)
    val wired = MicRouting.Companion.Port(4, AudioDeviceInfo.TYPE_WIRED_HEADSET, true)
    val bt = MicRouting.Companion.Port(7, sco, true)
    val playback = MicRouting.Companion.Port(8, a2dp, false)
    val scoOutput = MicRouting.Companion.Port(9, sco, false)
    check(MicRouting.selectInput(listOf(phone, playback, scoOutput)) == phone)
    check(MicRouting.selectInput(listOf(phone, bt, playback)) == bt)
    check(MicRouting.selectInput(listOf(phone, bt, wired)) == wired)
    check(MicRouting.selectInput(listOf(phone, playback)) == phone) // unplug headset
    check(MicRouting.selectInput(listOf(phone, bt), allowBluetooth = false) == phone)
    check(MicRouting.inputKind(null) == "unknown")
    check(MicRouting.inputKind(scoOutput) == "unknown")
    check(MicRouting.inputKind(playback) == "unknown")
    check(MicRouting.inputKind(bt) == "bluetooth")
    check(MicRouting.inputKind(wired) == "wired")
    println("11 Bluetooth classification + 10 input routing checks passed")
}
