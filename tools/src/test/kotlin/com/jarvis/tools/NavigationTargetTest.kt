package com.jarvis.tools

import org.junit.Assert.*
import org.junit.Test

class NavigationTargetTest {
    @Test fun `google requests a route while yandex apps search a textual address`() {
        val address = "Москва, Ленина 10 & офис #2"
        val google = NavigationTarget.forApp(address, "com.google.android.apps.maps")
        val maps = NavigationTarget.forApp(address, "ru.yandex.yandexmaps")
        val navi = NavigationTarget.forApp(address, "ru.yandex.yandexnavi")
        assertTrue(google.routeRequested)
        assertTrue(google.uri.startsWith("google.navigation:q="))
        assertFalse(maps.routeRequested)
        assertTrue(maps.uri.startsWith("yandexmaps://maps.yandex.ru/?text="))
        assertFalse(navi.routeRequested)
        assertTrue(navi.uri.startsWith("yandexnavi://map_search?text="))
        listOf(google, maps, navi).forEach {
            assertFalse(it.uri.contains(' '))
            assertTrue(it.uri.contains("%26"))
            assertTrue(it.uri.contains("%232"))
        }
    }

    @Test fun `unknown navigator and default handler get standard geo search`() {
        listOf(null, "other.maps").forEach {
            assertEquals(NavigationTarget.Target("geo:0,0?q=home", false), NavigationTarget.forApp("home", it))
        }
    }
}
