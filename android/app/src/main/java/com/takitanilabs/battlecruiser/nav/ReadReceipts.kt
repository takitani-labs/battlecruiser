package com.takitanilabs.battlecruiser.nav

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Tells the computer that a finished turn was read, once its end was on screen for a second. Only the conversation that
 * is open gets here, so a list or a strip cannot mark anything.
 */
class ReadReceipts(
    private val scope: CoroutineScope,
    /** If this conversation is still the one the person looks at. */
    private val watched: (Long) -> Boolean,
    private val send: suspend (thread: Long, turn: Long) -> Boolean,
    private val afterMs: Long = 1_000L,
) {
    private data class End(val thread: Long, val turn: Long)

    private val told = HashMap<Long, Long>()
    private var untold: End? = null
    private var job: Job? = null

    fun atEnd(thread: Long, turn: Long, unseen: Boolean) {
        if (told[thread] == turn && !unseen) return
        untold = End(thread, turn)
        again()
    }

    /** The app is in front or connected again. The end that is on screen may be from before that. */
    fun again() {
        val end = untold ?: return
        job?.cancel()
        job = scope.launch {
            delay(afterMs)
            if (!watched(end.thread) || !send(end.thread, end.turn)) return@launch
            told[end.thread] = end.turn
            if (untold == end) untold = null
        }
    }

    /** The end is out of view: another conversation, none, or a place further up. */
    fun leave() {
        untold = null
        job?.cancel()
        job = null
    }

    /** Another computer, whose threads have the same numbers. */
    fun reset() {
        leave()
        told.clear()
    }
}
