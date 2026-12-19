#!/usr/bin/env python3
"""Запись голосового набора владельца через микрофон телефона (Jarvis Free, debug).

Free пишет сырой микрофон (16 кГц, 16 бит) по команде adb; пока идёт запись, он не
реагирует на голос. Скрипт по очереди показывает фразы, отмечает время показа и
сохраняет каждый блок в corpus/<блок>.wav + corpus/<блок>.labels.tsv
(начало показа фразы в секундах от начала записи → фраза).

  python3 scripts/record_corpus.py            все блоки
  python3 scripts/record_corpus.py wake_cmd   один блок

Набор — личные данные (голос): папка corpus/ не попадает в git.
"""
import os, subprocess, sys, time, wave

ADB = os.path.expanduser("~/Android/Sdk/platform-tools/adb")
PKG = "com.jarvis.assistant"
RC = f"{PKG}/com.jarvis.app.DebugCommandReceiver"
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "corpus")

COMMANDS = [
    "который час", "какая погода", "придумай имя для кота", "статус систем",
    "включи фонарик", "сделай погромче", "поставь будильник на семь утра",
    "напомни купить хлеб", "открой телеграм", "что у меня завтра",
    "сколько заряда", "какой курс доллара", "включи музыку", "позвони маме",
    "что такое чёрная дыра", "переведи на английский добрый вечер",
    "посчитай двести на семь", "выключи звук", "какие новости", "сводка на день",
]

BLOCKS = {
    "wake_cmd": ("Скажите слитно, как обычно: «Джарвис, <команда>»",
                 [f"Джарвис, {c}" for c in COMMANDS], 5.0),
    "wake_pause": ("Скажите «Джарвис», паузу около секунды, затем команду",
                   [f"Джарвис … {c}" for c in COMMANDS[:10]], 6.0),
    "wake_only": ("Скажите только «Джарвис» (разной интонацией)", ["Джарвис"] * 10, 3.0),
    "far": ("Отойдите на 2–3 метра от телефона и скажите", [f"Джарвис, {c}" for c in COMMANDS[:10]], 5.0),
    "negative": ("Говорите что угодно, БЕЗ слова «Джарвис»: читайте текст, включите ТВ или музыку",
                 ["(говорите / фон)"] * 24, 5.0),
    # Длинный фон: телевизор, разговоры, звонки, музыка со словами — можно просто оставить телефон рядом.
    "negative_long": ("10 минут обычной жизни БЕЗ слова «Джарвис»: ТВ, разговоры, музыка — можно отойти",
                      [f"(фон, {m} мин)" for m in range(1, 11)], 60.0),
}


def serial():
    """Первый подключённый телефон (один и тот же телефон бывает виден дважды: по IP и через mdns)."""
    out = subprocess.run([ADB, "devices"], capture_output=True, text=True).stdout.splitlines()[1:]
    devs = [l.split("\t")[0] for l in out if l.strip().endswith("device")]
    if not devs:
        sys.exit("телефон не подключён: запустите JarvisPro-project/android/scripts/adb_wifi.sh")
    return devs[0]


SERIAL = None


def adb(*args, **kw):
    global SERIAL
    SERIAL = SERIAL or serial()
    return subprocess.run([ADB, "-s", SERIAL, *args], capture_output=True, timeout=30, **kw)


def ensure_connected():
    """Телефон на связи? Если отвалился — пробуем переподключиться по mdns."""
    global SERIAL
    for attempt in range(3):
        out = subprocess.run([ADB, "devices"], capture_output=True, text=True).stdout
        if any(l.strip().endswith("device") for l in out.splitlines()[1:]):
            SERIAL = serial()
            return True
        mdns = subprocess.run([ADB, "mdns", "services"], capture_output=True, text=True).stdout
        for l in mdns.splitlines():
            if "_adb-tls-connect" in l:
                subprocess.run([ADB, "connect", l.split()[-1]], capture_output=True, timeout=15)
        time.sleep(2)
    return False


def voice(action):
    r = adb("shell", "am", "broadcast", "-a", f"{PKG}.DEBUG_VOICE", "-n", RC, "--es", "action", action)
    if r.returncode != 0:
        raise RuntimeError(f"adb: {r.stderr.decode(errors='ignore').strip()}")


def dump_size():
    r = adb("shell", "run-as", PKG, "stat", "-c", "%s", "files/wake_dump.pcm")
    try:
        return int(r.stdout.strip())
    except ValueError:
        return 0


def record(name):
    title, phrases, gap = BLOCKS[name]
    print(f"\n=== {name}: {title} ===")
    input("Нажмите Enter, когда будете готовы…")
    if not ensure_connected():
        print("  ! телефон не на связи: разблокируйте его и проверьте «Отладку по Wi-Fi», затем запустите блок снова")
        return False
    voice("dump_delete")
    voice("dump_start")
    t0 = time.monotonic()
    labels = []
    # Free пишет через буфер 64 КБ (2 с звука): раньше 3 с файл на диске пустой даже при живой записи.
    time.sleep(3.0)
    if dump_size() == 0:
        voice("dump_stop")
        print("  ! Free не пишет звук: откройте Джарвис Free и включите его (он должен слушать), затем запустите блок снова")
        return False
    try:
        for i, p in enumerate(phrases, 1):
            labels.append((time.monotonic() - t0, p))
            print(f"  [{i:2}/{len(phrases)}]  {p}", flush=True)
            time.sleep(gap)
    finally:
        # Связь могла пропасть посреди блока: телефон при этом продолжает писать — ждём связь и забираем.
        while True:
            try:
                if ensure_connected():
                    voice("dump_stop")
                    break
            except Exception:
                pass
            input("  ! телефон отключился: разблокируйте его (запись на нём продолжается), затем нажмите Enter…")
    time.sleep(1.0)
    raw = adb("exec-out", "run-as", PKG, "cat", "files/wake_dump.pcm").stdout
    if len(raw) < 32000:
        print(f"  ! запись пустая ({len(raw)} байт): Free запущен и слушает?")
        return False
    os.makedirs(OUT, exist_ok=True)
    with wave.open(os.path.join(OUT, f"{name}.wav"), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000); w.writeframes(raw)
    with open(os.path.join(OUT, f"{name}.labels.tsv"), "w") as f:
        for t, p in labels:
            f.write(f"{t:.2f}\t{p}\n")
    voice("dump_delete")
    print(f"  сохранено: corpus/{name}.wav ({len(raw) / 32000:.0f} с)")
    return True


def recover(name):
    """Забрать запись, оставшуюся на телефоне после обрыва связи (без меток времени)."""
    if not ensure_connected():
        sys.exit("телефон не на связи")
    voice("dump_stop")
    time.sleep(1.0)
    raw = adb("exec-out", "run-as", PKG, "cat", "files/wake_dump.pcm").stdout
    if len(raw) < 32000:
        sys.exit(f"на телефоне нет записи ({len(raw)} байт)")
    os.makedirs(OUT, exist_ok=True)
    with wave.open(os.path.join(OUT, f"{name}.recovered.wav"), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000); w.writeframes(raw)
    voice("dump_delete")
    print(f"сохранено: corpus/{name}.recovered.wav ({len(raw) / 32000:.0f} с)")


def main():
    if sys.argv[1:2] == ["--recover"]:
        return recover(sys.argv[2] if len(sys.argv) > 2 else "wake_cmd")
    names = sys.argv[1:] or list(BLOCKS)
    unknown = [n for n in names if n not in BLOCKS]
    if unknown:
        sys.exit(f"неизвестные блоки: {unknown}; есть: {list(BLOCKS)}")
    failed = [n for n in names if not record(n)]
    if failed:
        print("\nНе записаны блоки:", " ".join(failed))
        print("Повторить только их:  python3 scripts/record_corpus.py", " ".join(failed))


if __name__ == "__main__":
    main()
