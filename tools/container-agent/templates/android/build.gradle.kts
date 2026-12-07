plugins {
    id("com.android.application") version "8.13.2"
    kotlin("android") version "2.0.21"
}

android {
    namespace = "dev.weapp.container.standalone"
    compileSdk = 36
    defaultConfig {
        applicationId = "__BUNDLE_ID__"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "__APP_VERSION__"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    // Keep the published native runtime inputs byte-identical inside the APK.
    packaging { jniLibs.keepDebugSymbols += setOf("**/libweapp_container_sdk.so", "**/libc++_shared.so") }
}

dependencies {
    implementation("io.github.weapp-container:weapp-container-android:__SDK_VERSION__")
}
