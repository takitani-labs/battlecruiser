import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

fun readCargoVersion(): Triple<String, Int, Int> {
    val cargoToml = rootProject.file("../Cargo.toml")
    if (cargoToml.exists()) {
        var inWorkspacePackage = false
        for (rawLine in cargoToml.readLines()) {
            val line = rawLine.trim()
            if (line.startsWith("[")) {
                inWorkspacePackage = line == "[workspace.package]"
                continue
            }
            if (inWorkspacePackage && line.startsWith("version")) {
                val match = Regex("""version\s*=\s*"(\d+)\.(\d+)\.(\d+)"""").find(line)
                if (match != null) {
                    val major = match.groupValues[1].toInt()
                    val minor = match.groupValues[2].toInt()
                    val patch = match.groupValues[3].toInt()
                    val code = major * 1_000_000 + minor * 1_000 + patch
                    return Triple("$major.$minor.$patch", code, 0)
                }
            }
        }
    }
    return Triple("0.2.0", 2000, 0)
}

val (appVersionName, appVersionCode, _) = readCargoVersion()

val keystoreProps = Properties().apply {
    val propsFile = rootProject.file("keystore.properties")
    if (propsFile.exists()) {
        propsFile.inputStream().use { load(it) }
    }
}

fun signingProp(envName: String, propName: String): String? =
    System.getenv(envName)?.takeIf { it.isNotBlank() }
        ?: keystoreProps.getProperty(propName)?.takeIf { it.isNotBlank() }

val releaseKeystorePath = signingProp("ANDROID_KEYSTORE_PATH", "storeFile")
val releaseStorePassword = signingProp("ANDROID_KEYSTORE_PASSWORD", "storePassword")
val releaseKeyAlias = signingProp("ANDROID_KEY_ALIAS", "keyAlias")
val releaseKeyPassword = signingProp("ANDROID_KEY_PASSWORD", "keyPassword")
val hasReleaseSigning = releaseKeystorePath != null &&
    releaseStorePassword != null &&
    releaseKeyAlias != null &&
    releaseKeyPassword != null

android {
    namespace = "com.takitanilabs.battlecruiser"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }

    defaultConfig {
        applicationId = "com.takitanilabs.battlecruiser"
        minSdk = 26
        targetSdk = 36
        versionCode = appVersionCode
        versionName = appVersionName

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = rootProject.file(releaseKeystorePath!!)
                storePassword = releaseStorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
            }
        }
    }

    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-debug"
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            // Use the persistent release key when configured (required for Obtainium in-place updates);
            // fall back to the local debug key for ad-hoc sideload builds.
            signingConfig = if (hasReleaseSigning) {
                signingConfigs.getByName("release")
            } else {
                signingConfigs.getByName("debug")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_21
        targetCompatibility = JavaVersion.VERSION_21
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources {
            excludes += setOf(
                "/META-INF/{AL2.0,LGPL2.1}",
                "/META-INF/*.kotlin_module",
                "DebugProbesKt.bin"
            )
        }
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
        unitTests.all { test ->
            System.getProperty("battlecruiser.liveUrl")?.let {
                test.systemProperty("battlecruiser.liveUrl", it)
            }
        }
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.runtime.compose)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.foundation)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.extended)

    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.okhttp)

    implementation(libs.camerax.core)
    implementation(libs.camerax.camera2)
    implementation(libs.camerax.lifecycle)
    implementation(libs.camerax.view)
    implementation(libs.zxing.core)

    constraints {
        // CameraX still asks for a version with GHSA-xxph-c9ww-hj94.
        implementation(libs.guava)
    }

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
    testImplementation(libs.okhttp.mockwebserver)
}
