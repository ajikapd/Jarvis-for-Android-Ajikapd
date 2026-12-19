package com.jarvis.audio

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioRecordingConfiguration
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.MediaRecorder
import android.os.SystemClock
import android.util.Log
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

data class AudioChunk(val samples: FloatArray)

data class AudioRouteStatus(val input: AudioDeviceKind?, val inputName: String?)

class AudioCapture(private val context: Context) {

    @Volatile private var audioRecord: AudioRecord? = null
    private var job: Job? = null
    private val _chunks = MutableSharedFlow<AudioChunk>(extraBufferCapacity = 64)
    val chunks: SharedFlow<AudioChunk> = _chunks

    val isRecording: Boolean get() = job?.isActive == true

    /** Время последнего чанка с настоящим звуком: заглушённый системой микрофон отдаёт нули. */
    @Volatile var lastSoundAtMs = 0L
        private set
    @Volatile var lastChunkAtMs = 0L
        private set
    @Volatile var readErrors = 0
        private set
    /** Система сообщила, что заглушила запись этого приложения. */
    @Volatile var clientSilenced = false
        private set

    private var silenceCallback: AudioManager.AudioRecordingCallback? = null
    private var echoCanceler: android.media.audiofx.AcousticEchoCanceler? = null
    private var sourceHasEchoCancel = false
    private val audioManager = context.getSystemService(AudioManager::class.java)
    private val _routeStatus = MutableStateFlow(AudioRouteStatus(null, null))
    val routeStatus: StateFlow<AudioRouteStatus> = _routeStatus.asStateFlow()
    private val deviceCallback = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(addedDevices: Array<out AudioDeviceInfo>) { routeChanged = true }
        override fun onAudioDevicesRemoved(removedDevices: Array<out AudioDeviceInfo>) { routeChanged = true }
    }
    @Volatile private var callbackRegistered = false
    @Volatile private var routeChanged = true
    private var preferredInputId: Int? = null
    private var actualInputId: Int? = null
    private var lastRouteCheck = 0L

    /**
     * Пока говорит сам ассистент: источник с подавлением эха глушит динамик в 10–50 раз,
     * и слово активации слышно поверх речи. В тишине нужен обычный MIC: тот режим режет дальнюю речь.
     */
    @Volatile var echoCancel = false

    fun hasPermission(): Boolean =
        ContextCompat.checkSelfPermission(
            context, Manifest.permission.RECORD_AUDIO
        ) == PackageManager.PERMISSION_GRANTED

    @Synchronized
    fun start(scope: CoroutineScope) {
        if (job?.isActive == true) return

        if (!callbackRegistered && audioManager != null) {
            callbackRegistered = runCatching {
                audioManager.registerAudioDeviceCallback(deviceCallback, android.os.Handler(context.mainLooper))
            }.isSuccess
        }
        try {
            refreshPreferredInput()
            openRecord(echoCancel)
        } catch (e: Exception) {
            stop()
            throw e
        }
        val now = SystemClock.elapsedRealtime()
        lastSoundAtMs = now
        lastChunkAtMs = now
        readErrors = 0

        job = scope.launch(Dispatchers.IO) {
            android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_AUDIO)
            val buf = ShortArray(CHUNK_SAMPLES)
            while (isActive) {
                val record = synchronized(this@AudioCapture) {
                    if (!isActive) return@launch
                    val now = SystemClock.elapsedRealtime()
                    if (routeChanged || now - lastRouteCheck >= ROUTE_CHECK_MS) {
                        refreshPreferredInput()
                    }
                    val cancelEcho = echoCancel
                    if (audioRecord == null || cancelEcho != sourceHasEchoCancel) {
                        closeRecord()
                        runCatching { openRecord(cancelEcho) }.onFailure {
                            readErrors++
                            closeRecord()
                        }
                    }
                    audioRecord
                }
                val read = runCatching { record?.read(buf, 0, buf.size) ?: 0 }
                    .getOrDefault(AudioRecord.ERROR_INVALID_OPERATION)
                if (!isActive) break
                if (read <= 0) {
                    // Ошибка чтения (например, перезапуск audioserver): без паузы цикл крутится вхолостую.
                    if (read < 0) readErrors++
                    delay(READ_ERROR_DELAY_MS)
                } else if (read > 0) {
                    val at = SystemClock.elapsedRealtime()
                    synchronized(this@AudioCapture) {
                        if (!isActive || record !== audioRecord) return@launch
                        updateRouteStatus()
                    }
                    lastChunkAtMs = at
                    for (i in 0 until read) {
                        if (buf[i].toInt() != 0) {
                            lastSoundAtMs = at
                            break
                        }
                    }
                    val floatBuf = FloatArray(read) { buf[it] / 32768.0f }
                    _chunks.emit(AudioChunk(floatBuf))
                }
            }
        }
    }

    @Synchronized
    fun stop() {
        job?.cancel()
        job = null
        closeRecord()
        if (callbackRegistered) {
            runCatching { audioManager?.unregisterAudioDeviceCallback(deviceCallback) }
            callbackRegistered = false
        }
    }

    /** Открытие и закрытие микрофона идут из разных потоков (остановка службы и цикл чтения). */
    private val recordLock = Any()

    @android.annotation.SuppressLint("MissingPermission") // Runtime check uses ContextCompat.
    private fun openRecord(cancelEcho: Boolean) = synchronized(recordLock) {
        if (!hasPermission()) throw SecurityException("Microphone permission is required")
        val bufSize = AudioRecord.getMinBufferSize(SAMPLE_RATE, CHANNEL_CONFIG, AUDIO_FORMAT)
        // MIC без жёсткого NS: VOICE_RECOGNITION часто режет дальнюю речь.
        // Wake и ASR получают один и тот же сырой сигнал.
        val source = if (cancelEcho) MediaRecorder.AudioSource.VOICE_COMMUNICATION else MediaRecorder.AudioSource.MIC
        val record = AudioRecord(source, SAMPLE_RATE, CHANNEL_CONFIG, AUDIO_FORMAT, bufSize * 2)
        audioRecord = record
        sourceHasEchoCancel = cancelEcho
        val input = preferredInput()
        if (record.setPreferredDevice(input)) preferredInputId = input?.id
        if (cancelEcho) {
            echoCanceler = android.media.audiofx.AcousticEchoCanceler.create(record.audioSessionId)
            echoCanceler?.enabled = true
        }
        registerSilenceCallback()
        record.startRecording()
    }

    /** Audio callbacks only mark a change; the capture thread performs the routing. */
    private fun refreshPreferredInput() = synchronized(recordLock) {
        routeChanged = false
        lastRouteCheck = SystemClock.elapsedRealtime()
        val input = preferredInput()
        if (input?.id != preferredInputId) {
            if (audioRecord?.setPreferredDevice(input) == true) preferredInputId = input?.id
        }
    }

    private fun preferredInput(): AudioDeviceInfo? {
        val inputs = audioManager?.getDevices(AudioManager.GET_DEVICES_INPUTS).orEmpty()
        // Проводная/USB-гарнитура — её микрофон; Bluetooth-микрофон без SCO не работает, там телефон.
        return inputs.firstOrNull {
            it.isSource && (it.type == AudioDeviceInfo.TYPE_WIRED_HEADSET || it.type == AudioDeviceInfo.TYPE_USB_HEADSET)
        } ?: inputs.firstOrNull { it.isSource && it.type == AudioDeviceInfo.TYPE_BUILTIN_MIC }
    }

    private fun updateRouteStatus() {
        val device = audioRecord?.routedDevice
        if (device?.id == actualInputId) return
        actualInputId = device?.id
        val name = device?.productName?.toString()
        val status = AudioRouteStatus(device?.let { AudioDeviceClassifier.classify(context, it) }, name)
        if (status != _routeStatus.value) {
            _routeStatus.value = status
            Log.i(TAG, "Recording route: ${status.input} ${status.inputName.orEmpty()}")
        }
    }

    /**
     * Закрывает микрофон и не бросает исключений. Раньше stop() у уже остановленной записи
     * и снятие незарегистрированного колбэка роняли приложение (Android 17, Infinix, Samsung).
     */
    private fun closeRecord() = synchronized(recordLock) {
        val record = audioRecord
        audioRecord = null
        preferredInputId = null
        actualInputId = null
        _routeStatus.value = AudioRouteStatus(null, null)
        val callback = silenceCallback
        silenceCallback = null
        clientSilenced = false
        if (record != null && callback != null) {
            runCatching { record.unregisterAudioRecordingCallback(callback) }
        }
        echoCanceler?.let { runCatching { it.release() } }
        echoCanceler = null
        if (record != null) {
            runCatching {
                if (record.state == AudioRecord.STATE_INITIALIZED &&
                    record.recordingState == AudioRecord.RECORDSTATE_RECORDING
                ) {
                    record.stop()
                }
            }
            runCatching { record.release() }
        }
    }

    private fun registerSilenceCallback() {
        val record = audioRecord ?: return
        val callback = object : AudioManager.AudioRecordingCallback() {
            override fun onRecordingConfigChanged(configs: List<AudioRecordingConfiguration>) {
                if (audioRecord !== record) return
                clientSilenced = configs.firstOrNull { it.clientAudioSessionId == record.audioSessionId }
                    ?.isClientSilenced ?: false
            }
        }
        record.registerAudioRecordingCallback(context.mainExecutor, callback)
        silenceCallback = callback
    }

    companion object {
        private const val TAG = "Jarvis.AudioRoute"
        private const val ROUTE_CHECK_MS = 1_000L
        private const val READ_ERROR_DELAY_MS = 200L
        const val SAMPLE_RATE = 16000
        const val CHUNK_SAMPLES = SAMPLE_RATE * 100 / 1000 // 100 ms
        private const val CHANNEL_CONFIG = AudioFormat.CHANNEL_IN_MONO
        private const val AUDIO_FORMAT = AudioFormat.ENCODING_PCM_16BIT
    }
}
