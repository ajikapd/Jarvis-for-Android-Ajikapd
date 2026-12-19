package com.jarvis.app

import android.Manifest
import android.content.Intent
import android.os.Bundle
import android.widget.Button
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import com.jarvis.onboarding.PermissionsHelper
import com.jarvis.screencontrol.JarvisAccessibilityService

/**
 * Онбординг Stage 1: микрофон, уведомления, оверлей, батарея, автозапуск,
 * Accessibility, Notification Listener, WRITE_SETTINGS + runtime для звонков/контактов/SMS.
 */
class OnboardingActivity : AppCompatActivity() {

    private val audioLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { refreshUi() }

    private val notificationLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { refreshUi() }

    /** Звонки, контакты, SMS… спрашиваем по кнопке «Запустить» и идём дальше, когда человек ответил. */
    private val runtimeBatchLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { finishOnboarding() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_onboarding)
        setupButtons()
        labelSteps()
        refreshUi()
    }

    override fun onResume() {
        super.onResume()
        refreshUi()
    }

    private fun setupButtons() {
        findViewById<Button>(R.id.btnRecordAudio).setOnClickListener {
            audioLauncher.launch(PermissionsHelper.audioRecordPermission())
        }
        findViewById<Button>(R.id.btnNotifications).setOnClickListener {
            PermissionsHelper.postNotificationsPermission()?.let { notificationLauncher.launch(it) }
                ?: refreshUi()
        }
        findViewById<Button>(R.id.btnOverlay).setOnClickListener {
            PermissionsHelper.openOverlaySettings(this)
        }
        findViewById<Button>(R.id.btnBattery).setOnClickListener {
            PermissionsHelper.openBatteryOptimizationSettings(this)
        }
        findViewById<Button>(R.id.btnAutoStart).setOnClickListener {
            // HyperOS не отдаёт статус автозапуска — фиксируем визит до открытия экрана.
            prefs().edit().putBoolean(PREF_AUTOSTART_VISITED, true).apply()
            refreshUi()
            PermissionsHelper.openAutoStartSettings(this)
        }
        findViewById<Button>(R.id.btnBgStart).setOnClickListener {
            PermissionsHelper.openBackgroundStartSettings(this)
        }
        findViewById<Button>(R.id.btnAccessibility).setOnClickListener {
            RestrictedSettingsHelp.thenOpen(this) { PermissionsHelper.openAccessibilitySettings(this) }
        }
        findViewById<Button>(R.id.btnNotificationListener).setOnClickListener {
            RestrictedSettingsHelp.thenOpen(this) { PermissionsHelper.openNotificationListenerSettings(this) }
        }
        findViewById<Button>(R.id.btnWriteSettings).setOnClickListener {
            PermissionsHelper.openWriteSettings(this)
        }
        findViewById<Button>(R.id.btnStart).setOnClickListener {
            // Раньше окно закрывалось сразу, и системный вопрос о разрешениях повисал над следующим
            // экраном (на части прошивок — терялся). Теперь — сначала ответ, потом дальше.
            if (!requestExtraRuntime()) finishOnboarding()
        }
        if (BuildConfig.DEBUG) {
            findViewById<com.google.android.material.card.MaterialCardView>(R.id.stepDebugConsole)
                .visibility = android.view.View.VISIBLE
            findViewById<Button>(R.id.btnDebugConsole).setOnClickListener {
                startActivity(Intent(this, TestConsoleActivity::class.java))
            }
        }
    }

    private var finished = false

    private fun finishOnboarding() {
        if (finished || isFinishing) return
        finished = true
        prefs().edit()
            .putBoolean(PREF_ONBOARDING_DONE, true)
            .putBoolean(PREF_AUTOSTART_VISITED, true)
            .apply()
        if (PermissionsHelper.isAudioRecordGranted(this)) VoiceController.start(this)
        // Дальше: выбор интерфейса, гид, сам интерфейс.
        UiMode.continueFrom(this)
    }

    /** true — системный вопрос показан, продолжим из его ответа. */
    private fun requestExtraRuntime(): Boolean {
        val needed = listOf(
            Manifest.permission.READ_CONTACTS,
            Manifest.permission.CALL_PHONE,
            Manifest.permission.READ_CALL_LOG,
            Manifest.permission.SEND_SMS,
            Manifest.permission.READ_SMS,
            Manifest.permission.WRITE_CALENDAR,
            Manifest.permission.READ_CALENDAR,
            Manifest.permission.READ_PHONE_STATE,
            Manifest.permission.ACCESS_COARSE_LOCATION,
        ).filter {
            ContextCompat.checkSelfPermission(this, it) !=
                android.content.pm.PackageManager.PERMISSION_GRANTED
        }
        if (needed.isEmpty()) return false
        return runCatching { runtimeBatchLauncher.launch(needed.toTypedArray()) }.isSuccess
    }

    /** Подписи пунктов понятными словами и с номерами по порядку (пункт автозапуска есть не везде). */
    private fun labelSteps() {
        val autostart = PermissionsHelper.hasAutoStartSettings(this)
        findViewById<android.view.View>(R.id.stepBgStart).visibility =
            if (PermissionsHelper.isXiaomi()) android.view.View.VISIBLE else android.view.View.GONE
        findViewById<android.view.View>(R.id.stepAutoStart).visibility =
            if (autostart) android.view.View.VISIBLE else android.view.View.GONE
        val steps = buildList {
            add(R.id.stepRecordAudioStatus to "Микрофон — слышать «Джарвис»")
            if (PermissionsHelper.postNotificationsPermission() != null) add(R.id.stepNotificationsStatus to "Уведомления — значок работы в фоне")
            add(R.id.stepOverlayStatus to "Поверх других приложений")
            add(R.id.stepBatteryStatus to "Работа в фоне без ограничений батареи")
            if (autostart) add(R.id.stepAutoStartStatus to "Автозапуск (${PermissionsHelper.vendorName()})")
            if (PermissionsHelper.isXiaomi()) add(R.id.stepBgStartStatus to "Окна в фоне — чтобы открывать приложения")
            add(R.id.stepAccessibilityStatus to "Спец. возможности — нажимать в приложениях")
            add(R.id.stepNotificationListenerStatus to "Чтение уведомлений и управление музыкой")
            add(R.id.stepWriteSettingsStatus to "Яркость и системные настройки")
        }
        steps.forEachIndexed { i, (id, text) -> findViewById<android.widget.TextView>(id).text = "${i + 1}. $text" }
        // До Android 13 разрешение на уведомления не нужно — пункт лишний.
        if (PermissionsHelper.postNotificationsPermission() == null) {
            findViewById<android.view.View>(R.id.stepNotifications).visibility = android.view.View.GONE
        }
        findViewById<Button>(R.id.btnStart).text = "Запустить Джарвиса"
        findViewById<android.widget.TextView>(R.id.subtitle).text = "Голосовой ассистент. " +
            (if (PermissionsHelper.postNotificationsPermission() != null) "Обязательны первые два пункта" else "Обязателен первый пункт") +
            ", остальное — по желанию."
    }

    private fun refreshUi() {
        val audioOk = PermissionsHelper.isAudioRecordGranted(this)
        val notifOk = PermissionsHelper.isPostNotificationsGranted(this)
        val overlayOk = PermissionsHelper.canDrawOverlays(this)
        val batteryOk = PermissionsHelper.isIgnoringBatteryOptimizations(this)
        val a11yOk = PermissionsHelper.isAccessibilityServiceEnabled(
            this,
            JarvisAccessibilityService::class.java,
        )
        val nlsOk = PermissionsHelper.isNotificationListenerEnabled(this)
        val writeOk = PermissionsHelper.canWriteSettings(this)

        setStatus(R.id.stepRecordAudio, R.id.btnRecordAudio, audioOk)
        setStatus(R.id.stepNotifications, R.id.btnNotifications, notifOk)
        setStatus(R.id.stepOverlay, R.id.btnOverlay, overlayOk)
        setStatus(R.id.stepBattery, R.id.btnBattery, batteryOk)
        // Реальная проверка автозапуска: подписка на boot-события + наличие OEM-настроек + визит.
        val autostartOk = PermissionsHelper.autoStartStatus(this, prefs().getBoolean(PREF_AUTOSTART_VISITED, false)).ready
        setStatus(R.id.stepAutoStart, R.id.btnAutoStart, autostartOk)
        setStatus(R.id.stepBgStart, R.id.btnBgStart, PermissionsHelper.canStartFromBackground(this))
        setStatus(R.id.stepAccessibility, R.id.btnAccessibility, a11yOk)
        setStatus(R.id.stepNotificationListener, R.id.btnNotificationListener, nlsOk)
        setStatus(R.id.stepWriteSettings, R.id.btnWriteSettings, writeOk)

        // Критичные: микрофон + уведомления. Остальное — желательно, но не блокирует Dashboard.
        val criticalsOk = audioOk && notifOk
        findViewById<Button>(R.id.btnStart).isEnabled = criticalsOk || BuildConfig.DEBUG
    }

    private fun setStatus(cardId: Int, btnId: Int, ok: Boolean) {
        val card = findViewById<com.google.android.material.card.MaterialCardView>(cardId)
        val btn = findViewById<Button>(btnId)
        if (ok) {
            card.strokeColor = ContextCompat.getColor(this, R.color.status_ok)
            card.strokeWidth = 3
            btn.text = "Готово"
            btn.isEnabled = false
        } else {
            card.strokeColor = ContextCompat.getColor(this, R.color.jarvis_primary)
            card.strokeWidth = 2
            btn.isEnabled = true
            btn.text = "Настроить"
        }
    }

    private fun prefs() = getSharedPreferences(PREFS, MODE_PRIVATE)

    companion object {
        const val PREFS = "jarvis_prefs"
        const val PREF_ONBOARDING_DONE = "onboarding_done_v1"
        const val PREF_AUTOSTART_VISITED = "autostart_visited_v1"

        /** Только первый запуск — не держим пользователя на онбординге вечно. */
        fun needsOnboarding(activity: AppCompatActivity): Boolean {
            val prefs = activity.getSharedPreferences(PREFS, MODE_PRIVATE)
            return !prefs.getBoolean(PREF_ONBOARDING_DONE, false)
        }
    }
}
