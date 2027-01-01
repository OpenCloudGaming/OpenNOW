import com.android.build.api.instrumentation.FramesComputationMode
import com.android.build.api.instrumentation.InstrumentationScope
import com.opencloudgaming.buildlogic.WebRtcAudioGuardFactory
import com.opencloudgaming.buildlogic.WebRtcTextureDeliveryFactory

plugins {
    id("com.android.application")
    id("com.google.gms.google-services")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

androidComponents.onVariants { variant ->
    variant.instrumentation.transformClassesWith(
        WebRtcAudioGuardFactory::class.java,
        InstrumentationScope.ALL,
    ) {}
    variant.instrumentation.transformClassesWith(
        WebRtcTextureDeliveryFactory::class.java,
        InstrumentationScope.ALL,
    ) {}
    variant.instrumentation.setAsmFramesComputationMode(
        FramesComputationMode.COMPUTE_FRAMES_FOR_INSTRUMENTED_METHODS,
    )
}

val bundleRequest = Regex(
    "bundle(?:Debug|Release)?|(?:package|sign)(?:Debug|Release)Bundle",
    RegexOption.IGNORE_CASE,
)
val buildingPlayReleaseBundle =
    providers.gradleProperty("distribution").orNull.equals("play-store", ignoreCase = true) ||
        gradle.startParameter.taskNames.any { taskName ->
            bundleRequest.matches(taskName.substringAfterLast(":"))
        }

val liveAdsInDebug = providers.gradleProperty("adMobLive").map(String::toBooleanStrict).orElse(false).get()
val liveAdMobAppId = "ca-app-pub-7122298728977161~1479293036"
val liveCatalogTopAdUnit = "ca-app-pub-7122298728977161/6903384802"
val liveCatalogInlineAdUnit = "ca-app-pub-7122298728977161/1978231300"
val testCatalogAdUnit = "ca-app-pub-3940256099942544/2247696110"
val liveColoursAdUnit = "ca-app-pub-7122298728977161/7896458732"
val liveQueueBannerAdUnit = "ca-app-pub-7122298728977161/8457821230"

android {
    namespace = "com.opencloudgaming.opennow"
    compileSdk {
        version = release(37) {
            minorApiLevel = 1
        }
    }

    defaultConfig {
        applicationId = "com.opencloudgaming.opennow"
        minSdk = 24
        // Android 17
        // target changes are audited; LAN access is permission-gated at its feature boundary.
        //noinspection EditedTargetSdkVersion
        targetSdk = 37
        versionCode = 257
        versionName = "3.0.1"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"

        buildConfigField("boolean", "APK_UPDATES_SUPPORTED", (!buildingPlayReleaseBundle).toString())
        buildConfigField("boolean", "PLAY_STORE_RELEASE", buildingPlayReleaseBundle.toString())
        buildConfigField("boolean", "LOCAL_APP_LAUNCHER_SUPPORTED", (!buildingPlayReleaseBundle).toString())

        ndk {
            // Keep legacy Intel TV devices eligible; App Bundles deliver only the matching ABI.
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64", "x86")
        }

    }

    buildTypes {
        debug {
            isMinifyEnabled = false
            val appId = if (liveAdsInDebug) liveAdMobAppId else "ca-app-pub-3940256099942544~3347511713"
            val topCatalogUnit = if (liveAdsInDebug) liveCatalogTopAdUnit else testCatalogAdUnit
            val inlineCatalogUnit = if (liveAdsInDebug) liveCatalogInlineAdUnit else testCatalogAdUnit
            val coloursUnit = if (liveAdsInDebug) liveColoursAdUnit else "ca-app-pub-3940256099942544/5224354917"
            val queueBannerUnit = if (liveAdsInDebug) liveQueueBannerAdUnit else "ca-app-pub-3940256099942544/9214589741"
            manifestPlaceholders["storeAdMobAppId"] = appId
            buildConfigField("String", "CATALOG_TOP_NATIVE_AD_UNIT_ID", "\"$topCatalogUnit\"")
            buildConfigField("String", "CATALOG_INLINE_NATIVE_AD_UNIT_ID", "\"$inlineCatalogUnit\"")
            buildConfigField("String", "COLOURS_REWARDED_AD_UNIT_ID", "\"$coloursUnit\"")
            buildConfigField("String", "QUEUE_BANNER_AD_UNIT_ID", "\"$queueBannerUnit\"")
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            manifestPlaceholders["storeAdMobAppId"] = liveAdMobAppId
            buildConfigField("String", "CATALOG_TOP_NATIVE_AD_UNIT_ID", "\"$liveCatalogTopAdUnit\"")
            buildConfigField("String", "CATALOG_INLINE_NATIVE_AD_UNIT_ID", "\"$liveCatalogInlineAdUnit\"")
            buildConfigField("String", "COLOURS_REWARDED_AD_UNIT_ID", "\"$liveColoursAdUnit\"")
            buildConfigField("String", "QUEUE_BANNER_AD_UNIT_ID", "\"$liveQueueBannerAdUnit\"")
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    sourceSets {
        // Xbox is shared. Only the sideload distribution includes Boosteroid and launcher integration.
        val distributionSource = if (buildingPlayReleaseBundle) "playBundle" else "sideload"
        listOf("debug", "release").forEach { buildType ->
            getByName(buildType).apply {
                manifest.srcFile("src/$distributionSource/AndroidManifest.xml")
                kotlin.directories.add("src/$distributionSource/java")
                assets.directories.add("src/$distributionSource/assets")
            }
        }
        if (!buildingPlayReleaseBundle) {
            getByName("test").kotlin.directories.add("src/testSideload/java")
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    externalNativeBuild {
        cmake {
            path = file("src/main/cpp/CMakeLists.txt")
            version = "3.22.1"
        }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
        resources {
            excludes += setOf(
                "META-INF/AL2.0",
                "META-INF/LGPL2.1",
                "META-INF/LICENSE*",
                "META-INF/NOTICE*",
            )
        }
    }

    lint {
        checkReleaseBuilds = false
    }
}

// Guard the packaging task too, so abbreviated or custom Gradle tasks cannot emit a sideload AAB.
if (!buildingPlayReleaseBundle) {
    tasks.configureEach {
        if (name.matches(Regex("package(?:Debug|Release)Bundle"))) {
            doFirst { throw GradleException("Build app bundles with -Pdistribution=play-store.") }
        }
    }
}

// New Android copy stays in the shared English source; Android XML is generated.
val touchButtonResources = layout.buildDirectory.dir("generated/touchButtonResources")
val touchButtonEnglishSource = rootProject.file("../locales/en.json")
val generateTouchButtonResources = tasks.register("generateTouchButtonResources") {
    inputs.file(touchButtonEnglishSource)
    outputs.dir(touchButtonResources)
    doLast {
        val source = groovy.json.JsonSlurper().parse(inputs.files.singleFile) as Map<*, *>
        val strings = (source["androidTouchButtons"] as Map<*, *>) +
            (source["androidStreamInput"] as Map<*, *>) +
            (source["androidStreamVideo"] as Map<*, *>) +
            (source["androidQueueSelector"] as Map<*, *>) +
            (source["androidSetup"] as Map<*, *>) +
            (source["androidGameShortcuts"] as Map<*, *>) +
            (source["androidBoosteroid"] as Map<*, *>) +
            (source["androidStoreAds"] as Map<*, *>) +
            (source["androidMonetization"] as Map<*, *>)
        fun xml(value: String) = value.replace("&", "&amp;").replace("<", "&lt;")
            .replace(">", "&gt;").replace("\"", "\\\"").replace("'", "\\'")
            .replace("\n", "\\n")
        val output = outputs.files.singleFile.resolve("values/touch_buttons.xml")
        output.parentFile.mkdirs()
        output.writeText("<resources>\n" + strings.entries.joinToString("\n") { (key, value) ->
            "    <string name=\"$key\">${xml(value as String)}</string>"
        } + "\n</resources>\n")
    }
}
android.sourceSets.getByName("main").res.directories.add(touchButtonResources.get().asFile.absolutePath)
tasks.named("preBuild").configure { dependsOn(generateTouchButtonResources) }

// Keep the editable changelog at the Android project root while packaging it as an app asset.
val changelogAssets = layout.buildDirectory.dir("generated/changelogAssets")
val packageChangelog = tasks.register<Copy>("packageChangelog") {
    from(rootProject.file("changelogs.json"))
    into(changelogAssets)
}
android.sourceSets.getByName("main").assets.directories.add(changelogAssets.get().asFile.absolutePath)
tasks.named("preBuild").configure { dependsOn(packageChangelog) }

val nvstJniOutput = layout.buildDirectory.dir("generated/nvstJniLibs")
val buildNvst = tasks.register<Exec>("buildNvst") {
    inputs.files(fileTree(rootProject.file("nvst")) { exclude("target/**") })
    inputs.file(rootProject.file("scripts/build_nvst.py"))
    outputs.dir(nvstJniOutput)
    val ndkDirectory = androidComponents.sdkComponents.ndkDirectory
    commandLine(
        if (System.getProperty("os.name").startsWith("Windows")) "python" else "python3",
        rootProject.file("scripts/build_nvst.py").absolutePath,
        ndkDirectory.get().asFile.absolutePath,
        nvstJniOutput.get().asFile.absolutePath,
    )
}
android.sourceSets.getByName("main").jniLibs.directories.add(nvstJniOutput.get().asFile.absolutePath)
tasks.named("preBuild").configure { dependsOn(buildNvst) }

kotlin {
    jvmToolchain(17)
    compilerOptions {
        // K2's FIR data-flow analysis is pathological on the streaming state machine. Kotlin's
        // supported 1.9 language mode keeps the stable frontend until that class is fully decomposed.
        languageVersion.set(org.jetbrains.kotlin.gradle.dsl.KotlinVersion.KOTLIN_1_9)
        // This app is one large Kotlin module. Parallelize JVM code generation so cold builds
        // do not leave the machine idling on a single backend thread.
        freeCompilerArgs.add("-Xbackend-threads=0")
    }
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2026.12.00")
    implementation(composeBom)
    androidTestImplementation(composeBom)
    implementation(platform("com.google.firebase:firebase-bom:35.3.0"))

    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.browser:browser:1.10.0")
    // Play App Update still requests Fragment 1.0.0 transitively through Play Services.
    implementation("androidx.fragment:fragment:1.9.2")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.core:core:1.20.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("androidx.media3:media3-common:1.11.2")
    implementation("androidx.media3:media3-exoplayer:1.11.2")
    implementation("androidx.media3:media3-ui:1.11.2")
    implementation("androidx.work:work-runtime:2.12.0")

    implementation("com.caverock:androidsvg-aar:1.4")
    implementation("io.coil-kt.coil3:coil-compose:3.6.3")
    implementation("io.coil-kt.coil3:coil-network-okhttp:3.6.3")

    implementation("com.squareup.okhttp3:logging-interceptor:5.5.1")
    implementation("com.squareup.okhttp3:okhttp-dnsoverhttps:5.5.1")
    implementation("com.squareup.okhttp3:okhttp:5.5.1")
    implementation("com.google.android.play:app-update:2.1.0")
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    implementation("com.google.android.gms:play-services-ads:25.6.0")
    implementation("com.google.android.ump:user-messaging-platform:4.0.0")
    implementation("com.google.firebase:firebase-analytics")
    implementation("com.google.mlkit:language-id:17.0.6")
    implementation("com.google.mlkit:genai-prompt:1.0.0")
    // Verify the buildSrc audio and texture transforms when updating WebRTC.
    implementation("io.github.webrtc-sdk:android:150.7871.10")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-protobuf:1.13.0")
    implementation("org.snakeyaml:snakeyaml-engine:3.2")

    debugImplementation("androidx.compose.ui:ui-tooling")
    debugImplementation("androidx.compose.ui:ui-test-manifest")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20261213")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.7.0")
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
}
