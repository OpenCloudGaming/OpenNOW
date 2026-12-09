plugins { java }

repositories {
    google()
    mavenCentral()
}

dependencies {
    // Keep aligned with the Android plugin in ../build.gradle.kts.
    implementation("com.android.tools.build:gradle-api:9.5.3") {
        // The app supplies the plugins; loading them here shadows its Kotlin/AGP versions.
        exclude(group = "com.android.tools.build", module = "gradle")
        exclude(group = "org.jetbrains.kotlin", module = "kotlin-gradle-plugin-api")
    }
    // Legacy AGP interfaces in gradle-api reference model types from the same classloader.
    runtimeOnly("com.android.tools.build:builder-model:9.5.3")
    implementation("org.ow2.asm:asm:9.11.1")
    testImplementation("junit:junit:4.13.2")
}

java { toolchain { languageVersion.set(JavaLanguageVersion.of(17)) } }
