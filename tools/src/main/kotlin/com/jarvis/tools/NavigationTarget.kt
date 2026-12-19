package com.jarvis.tools

import java.net.URLEncoder

/** Текстовый адрес: Google принимает запрос маршрута, приложения Яндекса — поиск (маршрут требует координат). */
object NavigationTarget {
    data class Target(val uri: String, val routeRequested: Boolean)

    fun forApp(destination: String, packageName: String?): Target {
        val encoded = URLEncoder.encode(destination, "UTF-8").replace("+", "%20")
        return when (packageName) {
            "com.google.android.apps.maps" -> Target("google.navigation:q=$encoded", true)
            "ru.yandex.yandexmaps" -> Target("yandexmaps://maps.yandex.ru/?text=$encoded", false)
            "ru.yandex.yandexnavi" -> Target("yandexnavi://map_search?text=$encoded", false)
            else -> Target("geo:0,0?q=$encoded", false)
        }
    }
}
