package com.takitanilabs.battlecruiser.service

import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState

/** What a notification about a thread says. A quiet one makes no sound. */
data class ThreadAlert(val body: String, val needsYou: Boolean, val quiet: Boolean = false)

object ThreadAlerts {
    /**
     * What to say about a change that just arrived. Nothing about a thread that is snoozed or closed, and nothing about
     * one that only came back to the open list with the question it already had.
     */
    fun of(before: ThreadInfo?, after: ThreadInfo, asks: Boolean, ends: Boolean): ThreadAlert? {
        if (!after.isOpen) return null
        if (after.needsYou) {
            if (before?.needsYou == true || !asks) return null
            val body = if (after.state is ThreadState.Approval) "Waiting for your approval" else "Has a question for you"
            return ThreadAlert(body, needsYou = true)
        }
        val finished = before?.state is ThreadState.Working && after.unseen && after.state !is ThreadState.Working
        if (!finished || !ends) return null
        return when (after.state) {
            ThreadState.Idle -> ThreadAlert("Done", needsYou = false)
            ThreadState.Background -> ThreadAlert("Running in the background", needsYou = false, quiet = true)
            ThreadState.Failed -> ThreadAlert("Failed", needsYou = false)
            is ThreadState.Limited -> ThreadAlert("Reached usage limit", needsYou = false)
            else -> ThreadAlert("Updated", needsYou = false)
        }
    }
}

/** A thread of one paired computer. Two computers number their threads alike, so the number alone says nothing. */
data class ThreadAddress(val hostId: String, val threadId: Long) {
    val tag: String get() = "$hostId:$threadId"

    /** Also the `data` of an intent, which keeps the intents of two computers apart. The pairing has no part in it. */
    val uri: String get() = "$SCHEME:$tag"

    companion object {
        const val SCHEME = "battlecruiser-thread"

        fun parse(uri: String?): ThreadAddress? {
            val rest = uri?.takeIf { it.startsWith("$SCHEME:") }?.substring(SCHEME.length + 1) ?: return null
            return ofTag(rest)
        }

        fun ofTag(tag: String?): ThreadAddress? {
            val host = tag?.substringBeforeLast(':', "").orEmpty()
            val thread = tag?.substringAfterLast(':')?.toLongOrNull() ?: return null
            return if (host.isEmpty() || thread <= 0L) null else ThreadAddress(host, thread)
        }
    }
}
