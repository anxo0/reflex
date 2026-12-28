plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// La misma versión que el programa del PC.
val webcamVersion: String = rootProject.file("../VERSION").readText().trim()
val versionParts = webcamVersion.split('.').map { it.toInt() }

android {
    namespace = "io.github.anxo0.reflex.webcam"
    compileSdk = 35

    defaultConfig {
        applicationId = "io.github.anxo0.reflex.webcam"
        minSdk = 26
        targetSdk = 35
        versionCode = versionParts[0] * 10000 + versionParts[1] * 100 + versionParts[2]
        versionName = webcamVersion
    }

    // Las letras son las mismas que en el PC: no se guardan dos veces.
    sourceSets["main"].assets.srcDir("../../../../assets/fonts")

    // Firma: la keystore llega por variables de entorno. Sin ella, la de pruebas.
    val keystore = System.getenv("REFLEX_KEYSTORE")
    signingConfigs {
        if (keystore != null) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("REFLEX_KEYSTORE_PASS")
                keyAlias = System.getenv("REFLEX_KEY_ALIAS")
                keyPassword = System.getenv("REFLEX_KEY_PASS")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
            signingConfig = signingConfigs.getByName(if (keystore != null) "release" else "debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    buildFeatures { compose = true }
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2024.12.01")
    implementation(composeBom)
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
}
