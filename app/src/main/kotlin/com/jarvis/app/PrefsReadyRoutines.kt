package com.jarvis.app

import android.content.Context
import com.jarvis.core.routines.CommandBuilder
import com.jarvis.core.routines.ReadyApp
import com.jarvis.core.routines.ReadyMode
import com.jarvis.core.routines.ReadyRoutine
import com.jarvis.core.routines.ReadyRoutineStore
import org.json.JSONObject

/** Атомарные записи SharedPreferences; подтверждаем сохранение только после commit. */
class PrefsReadyRoutines(context: Context) : ReadyRoutineStore {
    private val prefs = context.applicationContext.getSharedPreferences("jarvis_ready_routines", Context.MODE_PRIVATE)

    override fun app(mode: ReadyMode): ReadyApp? = synchronized(LOCK) {
        runCatching {
            val value = JSONObject(prefs.getString("app_${mode.name}", "{}").orEmpty())
            val pkg = value.getString("package")
            val label = value.getString("label")
            if (pkg.isBlank() || label.isBlank()) null else ReadyApp(pkg, label)
        }.getOrNull()
    }

    override fun setApp(mode: ReadyMode, app: ReadyApp): Boolean = synchronized(LOCK) {
        if (app.packageName.isBlank() || app.label.isBlank()) return@synchronized false
        runCatching {
            prefs.edit().putString("app_${mode.name}", JSONObject().put("package", app.packageName).put("label", app.label).toString()).commit()
        }.getOrDefault(false)
    }

    override fun aliases(): Map<String, ReadyRoutine> = synchronized(LOCK) {
        val saved = readAliases()
        buildMap {
            saved.keys().forEach { name ->
                runCatching {
                    val value = saved.getJSONObject(name)
                    put(name, ReadyRoutine(ReadyMode.valueOf(value.getString("mode")), value.getInt("minutes")))
                }
            }
        }
    }

    override fun saveAlias(name: String, routine: ReadyRoutine): Boolean = synchronized(LOCK) {
        val key = CommandBuilder.key(name)
        val all = readAliases()
        if (key.isBlank() || all.has(key)) return@synchronized false
        all.put(key, JSONObject().put("mode", routine.mode.name).put("minutes", routine.minutes))
        runCatching { prefs.edit().putString("aliases", all.toString()).commit() }.getOrDefault(false)
    }

    override fun removeAlias(name: String): Boolean = synchronized(LOCK) {
        val all = readAliases()
        if (all.remove(CommandBuilder.key(name)) == null) return@synchronized false
        runCatching { prefs.edit().putString("aliases", all.toString()).commit() }.getOrDefault(false)
    }

    private fun readAliases(): JSONObject = runCatching { JSONObject(prefs.getString("aliases", "{}").orEmpty()) }.getOrDefault(JSONObject())

    private companion object { val LOCK = Any() }
}
