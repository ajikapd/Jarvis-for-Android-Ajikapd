package com.jarvis.core.common

/**
 * Неофициальные клиенты, которые люди называют именем оригинала:
 * «открой телеграм» при установленном AyuGram должно открыть AyuGram.
 */
object AppFamilies {
    /** Официальные клиенты первыми. */
    val TELEGRAM = listOf(
        "org.telegram.messenger",
        "org.telegram.messenger.web",
        "org.thunderdog.challegram",
        "org.telegram.plus",
        "com.radolyn.ayugram",
        "com.exteragram.messenger",
        "tw.nekomimi.nekogram",
        "org.telegram.mdgram",
        "uz.unnarsx.cherrygram",
    )

    private val TELEGRAM_WORDS = setOf("телеграм", "телеграмм", "телега", "телегу", "тг", "telegram", "телеграме", "телеграмма")

    /** Пакеты семьи по сказанному названию; пусто, если название не семейное. */
    fun packagesFor(query: String): List<String> {
        val q = query.lowercase().trim().removePrefix("в ").trim()
        if (q in TELEGRAM_WORDS) return TELEGRAM
        return RUSSIAN_NAMES[q.replace("ё", "е")].orEmpty()
    }

    /**
     * Приложения с английским названием, которые зовут по-русски: «ютуб музыка» ≠ «YouTube Music»
     * ни по буквам, ни по звучанию — поиск по названию их не находил.
     */
    private val YT_MUSIC = listOf("com.google.android.apps.youtube.music")
    private val VK_MUSIC = listOf("com.uma.musicvk")
    private val RUSSIAN_NAMES = mapOf(
        "youtube музыка" to YT_MUSIC, "ютуб музыка" to YT_MUSIC, "ютуб мьюзик" to YT_MUSIC,
        "youtube music" to YT_MUSIC, "ютьюб музыка" to YT_MUSIC,
        "вк музыка" to VK_MUSIC, "vk музыка" to VK_MUSIC, "вконтакте музыка" to VK_MUSIC,
        "яндекс музыка" to listOf("ru.yandex.music"), "яндекс музыку" to listOf("ru.yandex.music"),
    )
}
