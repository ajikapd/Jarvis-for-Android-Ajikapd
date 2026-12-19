#!/usr/bin/env python3
"""Compile and run the shared Android input policy test with the cached Kotlin compiler.

Uses the same Android API jar as the apps. Runtime AudioManager tests live in Pro's
existing Robolectric suite; this smoke test covers the pure input policy and classifier.
"""
import os
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parent
cache = Path(os.environ.get("GRADLE_USER_HOME", str(Path.home() / ".gradle"))) / "caches/modules-2/files-2.1"
compiler_jars = []
for name in ["kotlin-compiler-embeddable", "kotlin-stdlib", "kotlin-script-runtime", "kotlin-reflect",
             "kotlinx-coroutines-core-jvm", "annotations"]:
    compiler_jars.extend(cache.glob(f"*/{name}/*/*/*.jar"))
assert any("kotlin-compiler-embeddable" in str(p) for p in compiler_jars), "Kotlin compiler cache is missing"
sdk = Path(os.environ.get("ANDROID_HOME", str(Path.home() / "Android/Sdk")))
android = sdk / "platforms/android-34/android.jar"
assert android.is_file(), f"Android API 34 is missing: {android}"
stdlib = list(cache.glob("org.jetbrains.kotlin/kotlin-stdlib/*/*/*.jar"))
java = str(Path(os.environ["JAVA_HOME"]) / "bin/java") if "JAVA_HOME" in os.environ else "java"
preferred_temp = Path("/tmp/opencode")
with tempfile.TemporaryDirectory(prefix="jarvis-mic-tests-", dir=preferred_temp if preferred_temp.is_dir() else None) as folder:
    jar = Path(folder) / "tests.jar"
    subprocess.run([java, "-cp", os.pathsep.join(map(str, compiler_jars)),
                    "org.jetbrains.kotlin.cli.jvm.K2JVMCompiler", "-no-stdlib", "-no-reflect", "-classpath",
                    os.pathsep.join(map(str, [android, *stdlib])), "-d", str(jar),
                    str(root / "src/main/kotlin/com/jarvis/core/platform/MicRouting.kt"),
                    str(root / "src/test/kotlin/com/jarvis/core/platform/MicRoutingTest.kt")], check=True)
    subprocess.run([java, "-cp", os.pathsep.join(map(str, [jar, android, *stdlib])),
                    "com.jarvis.core.platform.MicRoutingTestKt"], check=True)
