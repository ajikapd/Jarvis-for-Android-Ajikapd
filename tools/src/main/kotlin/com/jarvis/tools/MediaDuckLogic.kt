package com.jarvis.tools

/** Ordinary sessions own audio focus; only explicit volume commands may change media volume. */
object MediaDuckLogic {
    data class State(val active: Boolean = false, val holdForPause: Boolean = false)
    data class IdlePlan(val state: State, val hadPauseHold: Boolean)

    fun onWake(state: State): State = state.copy(active = true, holdForPause = false)
    fun onIdle(state: State): IdlePlan = IdlePlan(State(), state.holdForPause)

    fun applyStep(current: Int, max: Int, delta: Int): Int =
        (current.toLong() + delta).coerceIn(0, max.coerceAtLeast(0).toLong()).toInt()

    fun applySet(percent: Double, max: Int): Int {
        require(percent.isFinite()) { "Invalid volume percentage" }
        return (max.coerceAtLeast(0) * percent.coerceIn(0.0, 100.0) / 100.0).toInt()
    }
}
