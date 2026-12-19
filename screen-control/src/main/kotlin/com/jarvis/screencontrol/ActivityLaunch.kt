package com.jarvis.screencontrol

import android.content.Context
import android.content.Intent

/**
 * Открыть окно так, чтобы оно открылось и из фона: через службу спец. возможностей, если она
 * включена (системе так можно), иначе обычным способом. Ошибки — как у [Context.startActivity].
 */
fun Context.launchActivity(intent: Intent) {
    intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    if (!ScreenController.startActivity(intent)) startActivity(intent)
}
