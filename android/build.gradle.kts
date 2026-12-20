import org.jlleitschuh.gradle.ktlint.KtlintExtension

buildscript {
    repositories {
        google()
        mavenCentral()
    }
    dependencies {
        // Kotlin 2.4 class files require a newer D8 than the version bundled with AGP 8.
        classpath("com.android.tools:r8:9.1.57")
    }
    // Keep toolchain transitive dependencies aligned across AGP, lint and ktlint.
    val patches = Action<DependencyResolveDetails> {
        val fixed = when (requested.group) {
            "io.netty" -> if (requested.version.orEmpty().startsWith("4.1.")) "4.1.139.Final" else null
            "org.bouncycastle" -> "1.86"
            "ch.qos.logback" -> "1.5.35"
            else -> when ("${requested.group}:${requested.name}") {
                "com.google.crypto.tink:tink" -> "1.15.0"
                "com.google.guava:guava" -> "33.7.2-jre"
                "com.google.protobuf:protobuf-java", "com.google.protobuf:protobuf-kotlin" -> "3.25.8"
                "org.apache.commons:commons-lang3" -> "3.18.0"
                "org.apache.commons:commons-compress" -> "1.27.1"
                "org.apache.httpcomponents:httpclient" -> "4.5.14"
                "org.bitbucket.b_c:jose4j" -> "0.9.6"
                "org.jdom:jdom2" -> "2.0.6.1"
                else -> null
            }
        }
        // Only raise older releases. Keep newer transitive versions selected by future plugins.
        if (fixed != null) {
            fun parts(version: String) = version.substringBefore('-').split('.').mapNotNull { it.toIntOrNull() }
            val current = parts(requested.version.orEmpty())
            val target = parts(fixed)
            val index = target.indices.firstOrNull { target[it] != current.getOrNull(it) }
            if (index != null && target[index] > (current.getOrNull(index) ?: 0)) useVersion(fixed)
        }
    }
    configurations.classpath { resolutionStrategy.eachDependency(patches) }
    project.allprojects {
        configurations.configureEach {
            resolutionStrategy.eachDependency(patches)
        }
    }
}

plugins {
    id("com.android.application") version "8.13.2" apply false
    id("org.jetbrains.kotlin.android") version "2.4.21" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.4.21" apply false
    id("org.jetbrains.kotlin.plugin.serialization") version "2.4.21" apply false
    id("org.jlleitschuh.gradle.ktlint") version "14.2.0"
}

allprojects {
    pluginManager.withPlugin("org.jlleitschuh.gradle.ktlint") {
        configure<KtlintExtension> { version.set("1.7.1") }
    }
}
