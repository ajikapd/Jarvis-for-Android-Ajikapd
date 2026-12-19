'use strict';
const channel = new URLSearchParams(location.search).get('channel') === 'test' ? 'test' : 'stable';
for (const edition of ['free', 'pro']) {
  const info = document.getElementById(`${edition}-info`);
  const link = document.getElementById(`${edition}-link`);
  (async () => {
    const response = await fetch(`/android/${edition}/${channel}/updates.json`, {cache: 'no-cache'});
    if (!response.ok) throw new Error('not available');
    const r = await response.json();
    const apk = new URL(r.apk_url);
    const expectedPackage = edition === 'free' ? 'com.jarvis.assistant' : 'com.jarvis.pro';
    if (r.schema_version !== 1 || r.edition !== edition || r.channel !== channel || r.application_id !== expectedPackage ||
        typeof r.updates_enabled !== 'boolean' || !Number.isSafeInteger(r.latest_build) || !Number.isSafeInteger(r.size_bytes) ||
        r.size_bytes <= 0 || !Array.isArray(r.supported_abis) || typeof r.version_name !== 'string' ||
        apk.origin !== location.origin || apk.protocol !== 'https:' || apk.username || apk.password || apk.hash) throw new Error('invalid');
    if (!r.updates_enabled) { info.textContent = 'Загрузка временно приостановлена. Обратитесь в поддержку.'; return; }
    const sdkNames = {29: '10', 30: '11', 31: '12', 32: '12L', 33: '13', 34: '14', 35: '15', 36: '16'};
    info.textContent = `Версия ${r.version_name} (${r.latest_build}) · ${(r.size_bytes / 1048576).toFixed(1)} МБ · Android ${sdkNames[r.min_sdk] || `API ${r.min_sdk}`}+ · ${r.supported_abis.join(', ')}${channel === 'test' ? ' · тестовая версия' : ''}`;
    document.getElementById(`${edition}-notes`).textContent = typeof r.release_notes === 'string' ? r.release_notes : '';
    link.href = apk.href; link.hidden = false;
  })().catch(() => { info.textContent = 'Сейчас не удалось получить ссылку. Попробуйте позже или обратитесь в поддержку.'; });
}
