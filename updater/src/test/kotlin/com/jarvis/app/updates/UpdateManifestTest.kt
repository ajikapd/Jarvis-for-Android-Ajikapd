package com.jarvis.app.updates

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [29], manifest = Config.NONE)
class UpdateManifestTest {
    private fun json() = JSONObject().put("schema_version",1).put("edition","free")
        .put("application_id","com.jarvis.assistant").put("channel","test").put("updates_enabled",true)
        .put("latest_build",120).put("min_supported_build",115).put("version_name","1.4")
        .put("apk_url","https://download.example.com/120.apk").put("sha256","a".repeat(64))
        .put("size_bytes",100).put("min_sdk",29).put("supported_abis", org.json.JSONArray().put("arm64-v8a"))
        .put("release_notes", "Changes")
    private fun parse(s:String) = UpdateManifest.parse(s,"free","com.jarvis.assistant","test",setOf("download.example.com"))
    @Test fun validManifest() { assertEquals(120L,parse(json().toString()).build) }
    @Test fun malformedOrUnsupportedRejected() {
        val changes = mapOf<String,Any>("schema_version" to 2,"latest_build" to "120", "min_supported_build" to 121,
            "updates_enabled" to "true", "min_sdk" to 0, "size_bytes" to -1, "sha256" to "bad", "edition" to "pro",
            "application_id" to "com.jarvis.pro", "channel" to "stable", "apk_url" to "http://download.example.com/120.apk")
        changes.forEach { (key,value) -> assertThrows(key, Exception::class.java) { parse(json().put(key,value).toString()) } }
        assertThrows(Exception::class.java) { parse("not json") }
        assertThrows(Exception::class.java) { parse(json().apply { remove("sha256") }.toString()) }
    }
}
