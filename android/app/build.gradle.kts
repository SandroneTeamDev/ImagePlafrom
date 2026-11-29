plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "SandroneDevTeam.ImagePlafrom"
    compileSdk = 34
    buildToolsVersion = "36.0.0"

    defaultConfig {
        applicationId = "SandroneDevTeam.ImagePlafrom"
        minSdk = 24
        targetSdk = 34
        versionCode = 1
        versionName = "Alpha-α"
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
        debug {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }

    kotlinOptions {
        jvmTarget = "1.8"
    }

    buildFeatures {
        compose = true
    }

    composeOptions {
        kotlinCompilerExtensionVersion = "1.5.8"
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.12.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.7.0")
    implementation("androidx.activity:activity-compose:1.8.2")
    implementation("androidx.compose.ui:ui:1.6.4")
    implementation("androidx.compose.ui:ui-tooling-preview:1.6.4")
    implementation("androidx.compose.material3:material3:1.2.0")
    // 完整 Material Icons（Folder/Delete/Image 等）
    implementation("androidx.compose.material:material-icons-extended:1.6.4")

    // miuix 依赖：当前 Demo 使用 Material3 模仿 miuix/HyperOS 风格，未直接调用 miuix 组件。
    // 接入真正 miuix 组件时取消注释（坐标参考 reference/Updater-KMP/gradle/libs.versions.toml）：
    // implementation("top.yukonga.miuix.kmp:miuix-ui:0.9.4")
    // implementation("top.yukonga.miuix.kmp:miuix-icons:0.9.4")
    // implementation("top.yukonga.miuix.kmp:miuix-blur:0.9.4")
}

// 每次 assembleDebug 后自动把 APK 复制到工作区 out/apk，统一产物位置
afterEvaluate {
    val copyApkToOut by tasks.registering(Copy::class) {
        from("build/outputs/apk/debug/app-debug.apk")
        into("${rootProject.projectDir.parentFile}/out/apk")
    }
    tasks.named("assembleDebug") {
        finalizedBy(copyApkToOut)
    }
}
