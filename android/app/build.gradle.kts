// The Android app (M13, D151): GeckoView, with the feature crates through `crates/renegade-ffi`.
// `preBuild` cross-compiles the Rust library with cargo-ndk and generates its Kotlin bindings, so
// one `gradlew assembleDebug` builds everything (docs/specs/android.md).

buildscript {
    repositories { mavenCentral() }
    // AGP's built-in Kotlin is 2.2; GeckoView brings the 2.4 standard library, which needs a
    // compiler at least as new.
    dependencies { classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.4.21") }
}

plugins {
    id("com.android.application") version "9.5.3"
}

val repo: File = rootDir.parentFile
val ndkRelease = "29.0.14206865"
val abis = listOf("arm64-v8a", "x86_64")
val rustDir = layout.buildDirectory.dir("rust").get().asFile
val jniLibsDir = File(rustDir, "jniLibs")
val kotlinDir = File(rustDir, "kotlin")
val generatedAssets = File(rustDir, "assets")
// The app's version is the workspace's (`[workspace.package] version` in Cargo.toml).
val workspaceVersion = Regex("""(?m)^version = "([^"]+)"""")
    .find(File(repo, "Cargo.toml").readText())!!.groupValues[1]

android {
    namespace = "org.renegade.browser"
    compileSdk { version = release(37) { minorApiLevel = 2 } }
    ndkVersion = ndkRelease

    defaultConfig {
        applicationId = "org.renegade.browser"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = workspaceVersion
        ndk { abiFilters += abis }
    }

    sourceSets["main"].apply {
        // The packs' seed copies, straight from the repository (`lists/lists.json`…).
        assets.directories += File(repo, "packs").path
        assets.directories += generatedAssets.path
        jniLibs.directories += jniLibsDir.path
        kotlin.directories += kotlinDir.path
    }
}

val ndkDir = androidComponents.sdkComponents.sdkDirectory.map { it.dir("ndk/$ndkRelease").asFile }

// ponytail: always the release profile, even for a debug APK: a debug `adblock` is about a
// thousand times slower (ROADMAP, "Learned so far"). Cargo is incremental, so a rebuild is quick.
val cargoNdk = tasks.register<Exec>("cargoNdk") {
    workingDir = repo
    val args = mutableListOf("cargo", "ndk", "-P", "26", "-o", jniLibsDir.path)
    abis.forEach { args += listOf("-t", it) }
    args += listOf("build", "-p", "renegade-ffi", "--release")
    commandLine(args)
    environment("ANDROID_NDK_HOME", ndkDir.get().path)
}

// The bindings are read from the built library, so they always match it.
val uniffiBindgen = tasks.register<Exec>("uniffiBindgen") {
    dependsOn(cargoNdk)
    workingDir = repo
    commandLine(
        "cargo", "run", "-q", "-p", "renegade-ffi", "--features", "bindgen",
        "--bin", "uniffi-bindgen", "--", "generate",
        "--library", File(jniLibsDir, "x86_64/librenegade_ffi.so").path,
        "--language", "kotlin", "--no-format", "--out-dir", kotlinDir.path,
    )
}

// The vault's page agent and fill, the desktop's own (crates/renegade-vault/src), for the built-in
// extension's content script: `vault-lib.js` defines AGENT and FILL, which `vault.js` runs.
val vaultScripts = tasks.register("vaultScripts") {
    val src = File(repo, "crates/renegade-vault/src")
    val agent = File(src, "agent.js")
    val fill = File(src, "fill.js")
    val out = File(generatedAssets, "extension/vault-lib.js")
    inputs.files(agent, fill)
    outputs.file(out)
    doLast {
        out.parentFile.mkdirs()
        out.writeText(
            "// Made at build time from crates/renegade-vault/src/agent.js and fill.js.\n" +
                "const AGENT = " + agent.readText().trimEnd() + ";\n" +
                "const FILL = " + fill.readText().trimEnd() + ";\n",
        )
    }
}

tasks.named("preBuild") { dependsOn(uniffiBindgen, vaultScripts) }

dependencies {
    implementation("org.mozilla.geckoview:geckoview:161.0.20261118180411")
    // UniFFI's Kotlin calls the library through JNA.
    implementation("net.java.dev.jna:jna:5.19.1@aar")
}
