plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.android)
}

android {
    namespace = "com.jarvis.tools"
    compileSdk = 34

    defaultConfig {
        minSdk = 29
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
    testOptions.unitTests.isIncludeAndroidResources = true
}

dependencies {
    implementation(project(":core"))
    implementation(project(":screen-control"))
    implementation(project(":permissions-onboarding"))
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.androidx.media)
    testImplementation(libs.junit)
    testImplementation("org.robolectric:robolectric:4.14.1")
}
