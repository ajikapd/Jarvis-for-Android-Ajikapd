package com.jarvis.app

import android.Manifest
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Build
import android.os.SystemClock
import androidx.core.content.ContextCompat
import com.jarvis.core.common.model.RequestSource
import com.jarvis.core.common.model.UserRequest
import org.json.JSONArray
import org.json.JSONObject
import java.time.LocalDate
import java.util.UUID

/** A session groups adjacent requests. No timer, microphone work or background analysis. */
internal object PersonalLearning {
    private var session = UUID.randomUUID().toString()
    private var lastAt = 0L

    @Synchronized fun context(c: Context, request: UserRequest): JSONObject {
        val at = SystemClock.elapsedRealtime()
        if (at - lastAt > 90_000) session = UUID.randomUUID().toString()
        lastAt = at
        val words = request.text.lowercase().replace('ё', 'е')
        return JSONObject().put("interaction", request.requestId).put("session", session)
            .put("day", LocalDate.now().toString()).put("ambiguous", request.ambiguousAsr)
            .put("temporary", Regex("\\b(сегодня|разок|однократно)\\b").containsMatchIn(words))
            .put("automated", request.source !in setOf(RequestSource.VOICE, RequestSource.TEXT))
            .put("bluetooth", BluetoothConditions.connected(c)?.let(::JSONArray) ?: JSONObject.NULL)
    }
}

/** Device identity comes from Android profiles, never from a spoken name or a headphones flag. */
internal object BluetoothConditions {
    private val profiles = mutableMapOf<Int, BluetoothProfile>()
    private var started = false
    private fun permitted(c: Context) = Build.VERSION.SDK_INT < 31 ||
        ContextCompat.checkSelfPermission(c, Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED

    @Synchronized fun start(c: Context) {
        if (started || !permitted(c)) return
        val app = c.applicationContext
        val adapter = app.getSystemService(BluetoothManager::class.java)?.adapter ?: return
        val listener = object : BluetoothProfile.ServiceListener {
            override fun onServiceConnected(profile: Int, proxy: BluetoothProfile) { synchronized(BluetoothConditions) { profiles[profile] = proxy } }
            override fun onServiceDisconnected(profile: Int) { synchronized(BluetoothConditions) { profiles.remove(profile) } }
        }
        runCatching {
            adapter.getProfileProxy(app, listener, BluetoothProfile.A2DP)
            adapter.getProfileProxy(app, listener, BluetoothProfile.HEADSET)
            started = true
        }
    }

    @Synchronized fun connected(c: Context): List<String>? {
        if (!permitted(c)) return null
        start(c)
        return runCatching {
            val adapter = c.getSystemService(BluetoothManager::class.java)?.adapter ?: return null
            if (!adapter.isEnabled) return emptyList()
            if (profiles.size < 2) return null
            profiles.values.flatMap { it.connectedDevices }.map { it.address }.distinct()
        }.getOrNull()
    }

    fun devices(c: Context): List<Pair<String, String>> {
        if (!permitted(c)) return emptyList()
        start(c)
        return runCatching { c.getSystemService(BluetoothManager::class.java)?.adapter?.bondedDevices.orEmpty()
            .map { it.address to (it.name ?: "Bluetooth-устройство") }.sortedBy { it.second } }.getOrDefault(emptyList())
    }
}
