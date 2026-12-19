package com.jarvis.core.routines

/** Расчёты не зависят от процесса. В пределах одной загрузки часы таймера монотонные. */
data class TimerSchedule(val id: String, val started: Long, val endElapsed: Long, val endWall: Long, val boot: Int, val fired: Boolean = false) {
    fun remaining(elapsed: Long, wall: Long, currentBoot: Int): Long =
        if (fired) 0 else ((if (boot == currentBoot) endElapsed - elapsed else endWall - wall)).coerceAtLeast(0)

    fun add(ms: Long, elapsed: Long, wall: Long, currentBoot: Int): TimerSchedule {
        require(ms > 0 && remaining(elapsed, wall, currentBoot) > 0)
        val left = remaining(elapsed, wall, currentBoot) + ms
        require(left <= 86_400_000L)
        return copy(endElapsed = elapsed + left, endWall = wall + left, boot = currentBoot)
    }

    fun correct(ms: Long, elapsed: Long, wall: Long, currentBoot: Int): TimerSchedule {
        require(ms in 1..86_400_000L && boot == currentBoot && elapsed - started in 0..90_000L && !fired)
        val left = (started + ms - elapsed).coerceAtLeast(1)
        return copy(endElapsed = elapsed + left, endWall = wall + left)
    }
}
