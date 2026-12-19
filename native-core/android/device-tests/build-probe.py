#!/usr/bin/env python3
"""Build an ordinary, separate recording observer. No app data or audio is read."""
from pathlib import Path
import os
import subprocess
import zipfile

here = Path(__file__).resolve().parent
out = Path(os.environ.get("STAGE3_PROBE_OUT", "/tmp/opencode/jarvis-stage3-probe"))
sdk = Path.home() / "Android/Sdk"
tools = sdk / "build-tools/35.0.0"
android = sdk / "platforms/android-34/android.jar"
java = Path("/usr/lib/jvm/java-17-openjdk-amd64/bin")
classes = out / "classes"
classes.mkdir(parents=True, exist_ok=True)

def run(*args):
    subprocess.run([str(a) for a in args], check=True)

run(java / "javac", "--release", "8", "-cp", android, "-d", classes, *here.glob("*.java"))
run(tools / "d8", "--min-api", "29", "--lib", android, "--output", out, *classes.rglob("*.class"))
apk = out / "unsigned.apk"
run(tools / "aapt2", "link", "-I", android, "--manifest", here / "AndroidManifest.xml", "-o", apk)
with zipfile.ZipFile(apk, "a") as z:
    z.write(out / "classes.dex", "classes.dex")
run(tools / "zipalign", "-f", "4", apk, out / "aligned.apk")
run(tools / "apksigner", "sign", "--ks", Path.home() / ".android/debug.keystore", "--ks-pass", "pass:android",
    "--out", out / "probe.apk", out / "aligned.apk")
print(out / "probe.apk")
