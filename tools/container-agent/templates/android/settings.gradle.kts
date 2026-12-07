pluginManagement {
    repositories { google(); mavenCentral(); gradlePluginPortal() }
}

dependencyResolutionManagement {
    repositories {
        providers.gradleProperty("weappSdkRepository").orNull?.let { maven { url = uri(it) } }
        google()
        mavenCentral()
    }
}

rootProject.name = "StandaloneApp"
