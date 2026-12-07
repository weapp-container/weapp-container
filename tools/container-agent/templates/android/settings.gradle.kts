pluginManagement {
    repositories { google(); mavenCentral(); gradlePluginPortal() }
}

dependencyResolutionManagement {
    repositories {
        providers.gradleProperty("weappSdkRepository").orNull?.let { sdkRepository ->
            exclusiveContent {
                forRepository { maven { url = uri(sdkRepository) } }
                filter { includeModule("io.github.weapp-container", "weapp-container-android") }
            }
        }
        google()
        mavenCentral()
    }
}

rootProject.name = "StandaloneApp"
