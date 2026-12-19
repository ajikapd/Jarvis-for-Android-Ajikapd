# Проверки Free на физическом устройстве

Отдельный instrumentation APK проверяет установленную **release** Free с той же подписью.
В Free не добавляются тестовые приёмники, разрешения или точки удалённого исполнения.
Нужны JDK, Android SDK 34 / build-tools 34.0.0 и существующий ключ Free.

```sh
python3 tools/device-smoke/build.py
adb install -r build/device-smoke/device-smoke.apk
adb shell am instrument -w -r -e phase legacy com.jarvis.free.smoke/com.jarvis.free.smoke.DeviceChecks
# Установить новый release APK поверх 0.3.2-beta.1, затем:
adb shell am instrument -w -r -e phase smoke com.jarvis.free.smoke/com.jarvis.free.smoke.DeviceChecks
adb shell am instrument -w -r -e phase restart com.jarvis.free.smoke/com.jarvis.free.smoke.DeviceChecks
adb shell am instrument -w -r -e phase timer_arm -e seconds 15 com.jarvis.free.smoke/com.jarvis.free.smoke.DeviceChecks
# Дождаться срока, проверить системные логи / службу сигнала, затем:
adb shell am instrument -w -r -e phase timer_check com.jarvis.free.smoke/com.jarvis.free.smoke.DeviceChecks
# Проверка личных названий, успешного результата, офлайн-разрешения,
# защиты от неоднозначного ASR и удаления навыка:
adb shell am instrument -w -r -e phase learning com.jarvis.free.smoke/com.jarvis.free.smoke.DeviceChecks
# Исправление таймера, отзыв наблюдения и отмена выбора приложения:
adb shell am instrument -w -r -e phase learning_duration com.jarvis.free.smoke/com.jarvis.free.smoke.DeviceChecks
# Экран самообучения, карточки управления и переходы в каждом стиле:
adb shell am instrument -w -r -e phase interfaces com.jarvis.free.smoke/com.jarvis.free.smoke.DeviceChecks
# Минуты по умолчанию, секунды/часы, дробные значения, диапазон и отмена во всех трёх стилях:
adb shell am instrument -w -r -e phase duration_units com.jarvis.free.smoke/com.jarvis.free.smoke.DeviceChecks
# Громкость при обычных командах, молчании, ручном изменении, mute/unmute:
adb shell am instrument -w -r -e phase audio com.jarvis.free.smoke/com.jarvis.free.smoke.DeviceChecks
```

`interfaces` отдельно открывает общий экран в Classic, Modern и Premium; проверяет элементы
управления обучением и переходы «Навыки ↔ Сценарии». Не запускает домашнюю модель.

`duration_units` открывает настоящий диалог длительности в каждом стиле и управляет
его полем и переключателями через Android UiAutomation. Проверяет перевод единиц,
точку и запятую, границы от секунды до 24 часов и сохранение открытого диалога при
ошибке. Сценарии и правила пользователя не меняет; прежний стиль восстанавливает.

`audio` вызывает настоящий `MediaDuck` на Android, проверяет отсутствие записей нуля
при wake/озвучке/idle, освобождение фокуса, ручную громкость и явные команды mute/unmute.
Исходная громкость восстанавливается в `finally`. Проверка временно перехватывает
аудиофокус; слышимость последних звуков на физических часах проверяется отдельно.

`learning` использует отдельный Rust-файл и отдельные настройки таймера. Дополнительно
проверяет личное название, офлайн-повтор, объяснение, переобучение/откат, защиту от
неоднозначного ASR и показ действий без повторного таймера. Фаза запускает реальный Диктофон.
`learning_duration` использует свой изолированный файл и проверяет коррекцию «нет, на сорок»,
неизменность длительности сохранённой команды, отзыв наблюдения при отмене таймера и закрытие
выбора приложения фразой «Не надо». Ни одна фаза не проверяет микрофон или слышимость сигнала.

`legacy` запускается именно на 0.3.2-beta.1: сохраняет тестовое имя «проверка миграции»
с длительностью 40 минут через её `PrefsReadyRoutines`, выбирает Заметки и Google Карты.
На личном устройстве сначала сохраните прежние настройки этих двух режимов.
`smoke` создаёт «Репетицию» (12 минут + системный диктофон), проверяет разовые 5 минут,
изменение/отмену времени, обмен, постоянный ID, заметку и отложенную ссылку.
Проверка требует доступных `com.miui.notes`, `com.android.soundrecorder` и
`com.google.android.apps.maps`; произвольные приложения пользователя не удаляются и не отключаются.
`restart` закрывает только тестовую запись о текущем деле; ссылка остаётся доступной.

Для проверки доставки сигнала в обычном процессе используйте отдельную установку с
тестовыми данными. Фаза `timer_fixture` создаёт сценарий с 30-секундным таймером и
возвращает `command_id`. Запустите сценарий с помощью `ACTION_RUN` и URI
`jarvis-command://run/<command_id>`, затем сверните приложение. Для проверки холодного
запуска по сигналу завершите фоновый процесс через `am kill` и проверьте его PID.
Запустите `timer_check -e source shortcut -e command_id <command_id>` после срока. Обычное завершение
instrumentation может принудительно остановить целевое приложение, поэтому запускайте
сам сценарий вне instrumentation.

Каждая фаза возвращает `INSTRUMENTATION_CODE: -1` и JSON с выполненными утверждениями.
Сбой даёт код `0` и стек. Артефакты сборки лежат в игнорируемом `build/device-smoke`.
Эти проверки подают распознанный текст в общий исполнитель; они не проверяют акустику,
распознавание слова активации или факт слышимого звука. Такие результаты указываются отдельно.

## Имя, своё слово и женские голоса

Отдельный runner `IdentityChecks` работает с настоящим release APK и восстанавливает
изменённые настройки и прежний `custom_wake.bin` в `finally`:

```sh
adb shell am instrument -w -r -e phase settings com.jarvis.free.smoke/com.jarvis.free.smoke.IdentityChecks
adb shell am instrument -w -r -e phase voices com.jarvis.free.smoke/com.jarvis.free.smoke.IdentityChecks
adb shell am instrument -w -r -e phase remote -e url http://127.0.0.1:18787 com.jarvis.free.smoke/com.jarvis.free.smoke.IdentityChecks
adb shell am instrument -w -r -e phase wake com.jarvis.free.smoke/com.jarvis.free.smoke.IdentityChecks
```

`settings` меняет имя через реальные экраны во всех трёх стилях, проверяет валидацию,
повторное открытие, сброс и локальный ответ. `voices` синтезирует реальную PCM-речь
через штатный TTS-мост и JNI: Апрель, Сова и запасная Сова для Ксении без сервера.
Образцы сохраняются в `getExternalFilesDir()/identity-evidence`.

`remote` требует запущенный `jarvis-core/scripts/serve_silero_tts.py` с моделью Silero
и `adb reverse tcp:18787 tcp:18787`; проверяет действительный WAV 24 кГц от Ксении.
`wake` требует `device-piper-enroll.wav` и `device-piper-wake.wav` в
`getExternalFilesDir()/identity-fixtures`. Он воспроизводит пять тестовых слов через
динамик устройства и записывает их настоящим микрофоном, проверяет отмену, сохранение,
повторную активацию после перезапуска слуха и сброс. Это акустический тест с
синтетическим голосом; качество распознавания голоса конкретного владельца он не измеряет.
