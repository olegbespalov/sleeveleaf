plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
    id("org.jlleitschuh.gradle.ktlint")
}
val licenseAssets = layout.buildDirectory.dir("generated/appLicense")
val appLicense = tasks.register<Sync>("bundleAppLicense") {
    from(rootProject.file("../LICENSE"))
    into(licenseAssets)
}
tasks.named("preBuild") { dependsOn(appLicense) }

android {
    namespace = "io.sleeveleaf.scanner"
    compileSdk = 36

    defaultConfig {
        applicationId = "io.sleeveleaf.scanner"
        minSdk = 26
        targetSdk = 36
        versionCode = providers.gradleProperty("sleeveleafVersionCode").map { it.toInt() }.getOrElse(1)
        versionName = providers.gradleProperty("sleeveleafVersionName").getOrElse("0.1.0")
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    sourceSets["main"].assets.srcDir(licenseAssets)
    sourceSets["test"].resources.srcDir("../../fixtures/collection-sync")
    sourceSets["androidTest"].assets.srcDir("../../fixtures/collection-sync")
    androidResources { generateLocaleConfig = true }
    // Keep every available translation installed for offline per-app language changes.
    bundle { language { enableSplit = false } }
    lint {
        warningsAsErrors = true
        // Upgrade suggestions vary over time.
        informational += setOf("AndroidGradlePluginVersion", "GradleDependency", "NewerVersionAvailable")
        // CI tests API 36. A newer platform on the runner should flag an upgrade
        // without changing the app's compatibility behavior before we test it.
        if (defaultConfig.targetSdk == 36) informational += "OldTargetApi"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

// Resolve the same host tools as connectedDebugAndroidTest without booting a device.
tasks.register("verifyDeviceTestDependencies") {
    val tools = configurations.matching {
        it.isCanBeResolved && it.name.startsWith("_internal-unified-test-platform-")
    }
    doLast {
        check(tools.isNotEmpty()) { "No Android device test configurations found" }
        tools.forEach { it.resolve() }
    }
}

kotlin {
    compilerOptions {
        allWarningsAsErrors.set(true)
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}
// Keep the OSV release scan on the exact transitive dependencies Gradle resolves.
dependencyLocking {
    lockMode.set(LockMode.STRICT)
    // This metadata-only redirect has no artifact. Gradle writes it into
    // the lock but cannot resolve it on replay. The actual kotlin-stdlib stays locked.
    ignoredDependencies.add("org.jetbrains.kotlin:kotlin-stdlib-common")
}
configurations.configureEach {
    if (name == "releaseRuntimeClasspath") resolutionStrategy.activateDependencyLocking()
}
dependencies {
    val compose = platform("androidx.compose:compose-bom:2025.10.01")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.9.0")
    implementation(compose)
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.4")
    implementation("androidx.lifecycle:lifecycle-viewmodel-ktx:2.9.4")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.camera:camera-camera2:1.4.2")
    implementation("androidx.camera:camera-lifecycle:1.4.2")
    implementation("androidx.camera:camera-view:1.4.2")
    implementation("cz.adaptech.tesseract4android:tesseract4android:4.9.0")
    implementation("com.google.zxing:core:3.5.3")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation(compose)
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
}

// Lint runs with its own detached classpath outside the app's resolution strategy.
dependencies.components.withModule("com.android.tools.lint:lint-gradle") {
    allVariants {
        withDependencyConstraints {
            add("com.google.guava:guava:33.7.2-jre")
            add("org.apache.commons:commons-compress:1.27.1")
            add("org.apache.httpcomponents:httpclient:4.5.14")
            add("org.bouncycastle:bcprov-jdk18on:1.86")
            add("org.bouncycastle:bcpkix-jdk18on:1.86")
            add("org.bouncycastle:bcutil-jdk18on:1.86")
            add("com.google.protobuf:protobuf-java:3.25.8")
            add("org.apache.commons:commons-lang3:3.18.0")
        }
    }
}
