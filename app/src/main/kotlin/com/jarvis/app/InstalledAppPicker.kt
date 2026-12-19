package com.jarvis.app

import android.content.Intent
import android.graphics.drawable.BitmapDrawable
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.core.graphics.drawable.toBitmap
import androidx.lifecycle.lifecycleScope
import com.jarvis.app.ui.Ic
import com.jarvis.app.ui.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Свежий список и значки из Android при каждом открытии, без постоянного кэша. */
internal object InstalledAppPicker {
    fun show(host: AppCompatActivity, title: String = "Выберите своё приложение", onPick: (String, String) -> Unit) {
        host.lifecycleScope.launch {
            val apps = withContext(Dispatchers.IO) {
                val pm = host.packageManager
                val size = host.dp(36)
                pm.queryIntentActivities(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0)
                    .distinctBy { it.activityInfo.packageName }
                    .mapNotNull { resolved ->
                        runCatching {
                            val pkg = resolved.activityInfo.packageName
                            val name = resolved.loadLabel(pm).toString().ifBlank { pkg }
                            val icon = runCatching { resolved.loadIcon(pm) }.getOrElse { pm.defaultActivityIcon }
                            pkg to FreeCommandDialog.Item(name, image = BitmapDrawable(host.resources, icon.toBitmap(size, size)))
                        }.getOrNull()
                    }.sortedBy { it.second.title.lowercase() }
            }
            if (host.isFinishing || host.isDestroyed) return@launch
            if (apps.isEmpty()) {
                Toast.makeText(host, "Не удалось получить список приложений", Toast.LENGTH_LONG).show()
                return@launch
            }
            FreeCommandDialog.Builder(host).setTitle(title).setIcon(Ic.GRID)
                .setSubtitle("Приложения на этом телефоне")
                .setItems(apps.map { it.second }) { _, index -> onPick(apps[index].first, apps[index].second.title) }
                .setNegativeButton("Отмена", null).show()
        }
    }
}
