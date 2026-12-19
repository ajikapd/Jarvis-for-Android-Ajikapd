package com.jarvis.app.assist

import android.content.Intent
import android.os.Bundle
import android.os.RemoteException
import android.speech.RecognitionService
import android.speech.SpeechRecognizer
import android.util.Log
import com.jarvis.app.VoiceController
import com.jarvis.core.common.model.UserRequest

/**
 * RecognitionService поверх единого голосового пайплайна Джарвиса.
 *
 * Не захватывает микрофон сам и не создаёт второй ASR: запускает (или переиспользует)
 * [com.jarvis.app.VoiceService] / [com.jarvis.app.VoiceEngine], который уже владеет захватом и
 * готовым ASR-слоем (`HybridAsrBridge`, `CloudAsrFactory`), и пробрасывает парциалы и финал
 * через [android.speech.RecognitionService.Callback].
 */
class JarvisRecognitionService : RecognitionService() {

    @Volatile private var listener: Callback? = null

    private val forwarder = object : VoiceController.Listener {
        override fun onWake() {
            try {
                listener?.beginningOfSpeech()
            } catch (_: RemoteException) {
            } catch (_: Throwable) {
            }
        }

        override fun onRequest(request: UserRequest) {
            deliverFinal(request.text)
        }

        override fun onPartial(text: String) {
            if (text.isBlank()) return
            try {
                listener?.partialResults(bundleOf(text))
            } catch (_: RemoteException) {
            } catch (_: Throwable) {
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        VoiceController.addListener(forwarder)
    }

    override fun onStartListening(recognizerIntent: Intent, listener: Callback) {
        Log.d(TAG, "onStartListening → VoiceService/VoiceEngine bridge")
        this.listener = listener
        try {
            listener.readyForSpeech(null)
        } catch (_: RemoteException) {
        } catch (_: Throwable) {
        }
        val app = applicationContext
        // Тот же VoiceService; отдельный микрофон/ASR не поднимаем.
        runCatching {
            VoiceController.startFromSystemAssist(app)
        }.onFailure {
            Log.w(TAG, "start VoiceService failed: ${it.message}")
            error(listener, SpeechRecognizer.ERROR_CLIENT)
            this.listener = null
            return
        }
        // Попросить единый движок слушать команду (без второго захвата).
        VoiceController.manualWake()
    }

    override fun onStopListening(listener: Callback) {
        Log.d(TAG, "onStopListening")
        try {
            listener.endOfSpeech()
        } catch (_: RemoteException) {
        } catch (_: Throwable) {
        }
        VoiceController.cancelTurn(applicationContext)
    }

    override fun onCancel(listener: Callback) {
        Log.d(TAG, "onCancel")
        VoiceController.cancelTurn(applicationContext)
        this.listener = null
    }

    override fun onDestroy() {
        VoiceController.removeListener(forwarder)
        listener = null
        super.onDestroy()
    }

    private fun deliverFinal(text: String) {
        if (text.isBlank()) return
        val l = listener ?: return
        try {
            l.endOfSpeech()
            l.results(bundleOf(text))
        } catch (_: RemoteException) {
        } catch (_: Throwable) {
        }
    }

    private fun error(listener: Callback, code: Int) {
        try {
            listener.error(code)
        } catch (_: RemoteException) {
        } catch (_: Throwable) {
        }
    }

    private fun bundleOf(text: String): Bundle {
        val b = Bundle()
        b.putStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION, arrayListOf(text))
        return b
    }

    companion object {
        private const val TAG = "Jarvis.Recognition"
    }
}
