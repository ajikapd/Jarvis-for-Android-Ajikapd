#!/usr/bin/env python3
"""Build an external, equally signed instrumentation APK; nothing is added to the shipped app."""
import os
from pathlib import Path
import subprocess
import zipfile

here = Path(__file__).resolve().parent
sdk = Path(os.environ.get("ANDROID_HOME", str(Path.home() / "Android/Sdk")))
if not (sdk / "platforms/android-34/android.jar").is_file():
    sdk = Path.home() / "Android/Sdk"
tools = sdk / "build-tools/34.0.0"
android = sdk / "platforms/android-34/android.jar"
out = here.parents[1] / "build/device-smoke"
java = Path(os.environ.get("JAVA_HOME", "/usr/lib/jvm/java-17-openjdk-amd64"))
out.mkdir(parents=True, exist_ok=True)
classes = out / "classes"
classes.mkdir(exist_ok=True)

def run(*args):
    subprocess.run([str(a) for a in args], check=True, env={**os.environ, "JAVA_HOME": str(java), "PATH": str(java / "bin") + os.pathsep + os.environ["PATH"]})

run(java / "bin/javac", "-encoding", "UTF-8", "--release", "8", "-cp", android, "-d", classes, *sorted(here.glob("*.java")))
run(tools / "d8", "--min-api", "29", "--lib", android, "--output", out, *classes.rglob("*.class"))
apk = out / "device-smoke-unsigned.apk"
run(tools / "aapt", "package", "-f", "-M", here / "AndroidManifest.xml", "-I", android, "-F", apk)
with zipfile.ZipFile(apk, "a") as z:
    z.write(out / "classes.dex", "classes.dex")
aligned = out / "device-smoke-aligned.apk"
run(tools / "zipalign", "-f", "4", apk, aligned)
signed = out / "device-smoke.apk"
# This is the existing public Android debug key used by every Free beta.
run(tools / "apksigner", "sign", "--ks", Path.home() / ".android/debug.keystore", "--ks-key-alias", "androiddebugkey", "--ks-pass", "pass:android", "--key-pass", "pass:android", "--out", signed, aligned)
print(signed)
