import java.net.URI

plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.android)
}
val updateBase = providers.gradleProperty("updatesBaseUrl").orElse("https://jarvis.servermy.ru").get().trimEnd('/')
val channel = providers.gradleProperty("updatesChannel").orElse("test").get()
require(channel in listOf("stable", "test")) { "Invalid updatesChannel" }
if (updateBase.isNotEmpty()) {
    val uri = URI(updateBase)
    require(uri.scheme == "https" && uri.host != null && uri.userInfo == null && uri.query == null && uri.fragment == null && (uri.port == -1 || uri.port == 443)) { "updatesBaseUrl must be a plain HTTPS base URL" }
}
fun literal(value: String) = "\"" + value.replace("\\", "\\\\").replace("\"", "\\\"") + "\""
android {
    namespace = "com.jarvis.app.updates"
    compileSdk = 34
    defaultConfig {
        minSdk = 29
        buildConfigField("String", "UPDATES_EDITION", literal("free"))
        buildConfigField("String", "UPDATES_CHANNEL", literal(channel))
        buildConfigField("String", "UPDATES_URL", literal(if (updateBase.isEmpty()) "" else "$updateBase/android/free/$channel/updates.json"))
        buildConfigField("String", "UPDATES_HOSTS", literal(if (updateBase.isEmpty()) "" else URI(updateBase).host.lowercase()))
    }
    buildFeatures { buildConfig = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    testOptions.unitTests.isIncludeAndroidResources = true
}
dependencies {
    implementation(libs.androidx.core.ktx)
    testImplementation(libs.junit)
    testImplementation("org.robolectric:robolectric:4.14.1")
}
