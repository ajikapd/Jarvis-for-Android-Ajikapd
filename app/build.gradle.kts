
plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
}
// Rust-ядро (jarvis-core рядом с проектом): слух и понимание команд. Сюда собираются библиотека,
// Kotlin-привязки, модели слуха и женские голоса. Основной голос Free — собственный sherpa/Piper.
val jarvisCoreOut = layout.buildDirectory.dir("generated/jarvis-core")
val jarvisCoreDir: File = (findProperty("jarvisCoreDir") as String?)?.let(::File)
    ?: rootProject.file("native-core").takeIf { it.isDirectory }
    ?: rootProject.file("../jarvis-core")
val modelRoot = jarvisCoreDir
val gigaamModelDir = jarvisCoreDir.parentFile.resolve(".build-tmp/asr-20261219/gigaam-v4-ctc")
val gigaamRuntime by configurations.creating

dependencies {
    implementation(project(":updater"))
    gigaamRuntime("com.microsoft.onnxruntime:onnxruntime-android:1.30.0@aar") }

android {
    namespace = "com.jarvis.app"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.jarvis.assistant"
        minSdk = 29
        targetSdk = 34
        // 2 — слух и понимание команд из Rust-ядра (встаёт поверх версии 1).
        // 3 — стабильная бета: исправления вылетов у тестеров, разные фирмы телефонов.
        // 8 — wake Vosk + MediaDuck (как Pro), без смены слова активации и Pro-only экранов.
        // 9 — регрессионные тесты MediaDuckLogic + атомарный step через чистую логику.
        // 10 — Vosk+voiceid: отложенная проверка владельца после partial-fire (как в логах Free).
        // 11 — готовые сценарии «Я собираюсь…» и «Назови это…».
        // 14 — имя, своё слово активации и женские голоса доступны во Free.
        versionCode = 15
        versionName = "0.4.0-beta.4"
        // Запись голосовых фрагментов для замера моделей узнавания (tools/voice_bench.py).
        // Только для своей сборки: ./gradlew :app:assembleDebug -PvoiceClips=true
        buildConfigField("boolean", "VOICE_CLIPS", (findProperty("voiceClips") == "true").toString())
        ndk {
            abiFilters += listOf("arm64-v8a")
        }
    }

    // Все версии Free, которые уже стоят у людей, подписаны этим ключом (~/.android/debug.keystore,
    // сертификат 27:EA:F9:02…). Сборка выпуска подписывается им же — иначе не встанет поверх.
    // Сама сборка выпуска не отладочная: без run-as, без отладочного приёмника команд.
    signingConfigs {
        create("shared") {
            storeFile = file(System.getProperty("user.home") + "/.android/debug.keystore")
            storePassword = "android"
            keyAlias = "androiddebugkey"
            keyPassword = "android"
        }
    }
    buildTypes {
        getByName("release") {
            // Без R8: sherpa-onnx, onnxruntime и llama читают поля и классы из JNI по именам —
            // после переименования приложение падает при загрузке голоса (JNI fid == null).
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("shared")
        }
    }

    androidResources {
        noCompress += listOf("onnx", "tflite", "bin")
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
            pickFirsts += setOf(
                "**/libonnxruntime.so",
                "**/libc++_shared.so",
                "**/libjarvis_gigaam.so",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
    buildFeatures {
        buildConfig = true
    }
    sourceSets["main"].java.srcDir(jarvisCoreOut.map { it.dir("kotlin") })
    sourceSets["main"].java.srcDir(jarvisCoreDir.resolve("android/src/main/kotlin"))
    sourceSets["main"].jniLibs.srcDir(jarvisCoreOut.map { it.dir("jniLibs") })
    // Strict GigaAM supplies the matching ONNX Runtime from its 1.30.0 AAR.
    // Exclude the older checked-in runtime; keeping both creates a duplicate JNI entry.
    sourceSets["main"].jniLibs.exclude("**/libonnxruntime.so")
    sourceSets["main"].assets.srcDir(jarvisCoreOut.map { it.dir("assets") })
}

dependencies {
    implementation(project(":core"))
    implementation(project(":background-service"))
    implementation(project(":permissions-onboarding"))
    implementation(project(":brain"))
    implementation(project(":tools"))
    implementation(project(":screen-control"))
    implementation(project(":audio-engine"))
    implementation(project(":asr-engine"))
    implementation(project(":wakeword-engine"))
    implementation(project(":tts-engine"))

    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.appcompat)
    implementation(libs.material)
    implementation(libs.androidx.constraintlayout)
    implementation(libs.androidx.preference.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.commons.compress)
    implementation(libs.llama.android)
    // Сгенерированные uniffi-привязки ядра вызывают его через JNA.
    implementation("net.java.dev.jna:jna:5.17.0@aar")
}

val buildJarvisCore by tasks.registering(Exec::class) {
    description = "Собирает Rust-ядро (слух и понимание) и Kotlin-привязки"
    workingDir = jarvisCoreDir
    environment("NO_TTS", "1")
    environment("JARVIS_PRO_TTS_APRIL", "1")
    inputs.property("additionalVoices", true)
    // Free remains on the stable OWW v2 classifier; V3 is an explicit Pro build option.
    inputs.property("wakeV3", false)
    environment("JARVIS_PRO_WAKE_VOSK", "1")
    commandLine("bash", "scripts/build-android.sh", jarvisCoreOut.get().asFile.absolutePath, "release")
    environment("JARVIS_STRICT_GIGAAM", "1")
    inputs.property("strictGigaam", true)
    inputs.file(jarvisCoreDir.resolve("scripts/build-android.sh"))
    inputs.dir(jarvisCoreDir.resolve("native"))
    inputs.dir(gigaamModelDir)
    inputs.files(gigaamRuntime)
    doFirst {
        environment("JARVIS_GIGAAM_AAR", gigaamRuntime.singleFile.absolutePath)
        environment("JARVIS_GIGAAM_MODELS", gigaamModelDir.absolutePath)
    }
    environment("JARVIS_MODEL_ROOT", modelRoot.absolutePath)
    inputs.dir(modelRoot.resolve("models"))
    inputs.dir(jarvisCoreDir.resolve("crates"))
    inputs.dir(jarvisCoreDir.resolve("models"))
    inputs.file(jarvisCoreDir.resolve("Cargo.toml"))
    inputs.file(jarvisCoreDir.resolve("Cargo.lock"))
    inputs.file(jarvisCoreDir.resolve("scripts/build-android.sh"))
    outputs.dir(jarvisCoreOut)
}
tasks.named("preBuild") { dependsOn(buildJarvisCore) }
