package com.takitanilabs.battlecruiser.service

import kotlinx.coroutines.delay
import java.util.concurrent.ConcurrentHashMap

/**
 * Takes away the notification that somebody replied to, and leaves alone what came into its place since then. Every
 * notification of a thread is counted here, because Android does not tell of one that is still on its way.
 */
class ThreadPlaces {
    private val shown = ConcurrentHashMap<String, Int>()

    fun filled(tag: String) {
        shown.merge(tag, 1, Int::plus)
    }

    /**
     * Since Android 15 a notification that somebody replied to stays when it is cancelled, unless it was posted again
     * after that.
     */
    suspend fun clear(tag: String, postAgain: () -> Boolean, cancel: () -> Unit) {
        val mine = shown[tag]
        // Android marks it after it handed over the reply.
        delay(1_000L)
        if (shown[tag] != mine || !postAgain()) return
        // A cancel at once would still find the old one.
        delay(500L)
        if (shown[tag] == mine) cancel()
    }
}
