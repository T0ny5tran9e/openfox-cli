plugins {
    id("org.jetbrains.kotlin.jvm") version "1.9.24"
    id("org.jetbrains.intellij.platform") version "2.1.0"
}

group = "com.openfox"
version = "0.0.1"

repositories {
    mavenCentral()
    intellijPlatform {
        defaultRepositories()
    }
}

dependencies {
    intellijPlatform {
        // Local IDE/SDK required. Never commit SDK binaries.
        // Example: intellijIdeaCommunity("2024.2")
        // For tests/builds, configure a local IDE or instrumented platform per your environment.
        intellijIdeaCommunity("2024.2")
        bundledPlugin("com.intellij.java")
        instrumentationTools()
    }
    testImplementation(kotlin("test"))
    testImplementation("junit:junit:4.13.2")
}

kotlin {
    jvmToolchain(17)
}

tasks {
    patchPluginXml {
        sinceBuild.set("242")
        untilBuild.set("")
    }

    // `./gradlew test` runs the pure mapping/notification unit tests.
    // `./gradlew buildPlugin` builds the installable ZIP (requires local IDE/SDK resolution).
    test {
        useJUnit()
    }
}
