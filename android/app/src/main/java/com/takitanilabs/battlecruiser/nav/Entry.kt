package com.takitanilabs.battlecruiser.nav

import com.takitanilabs.battlecruiser.ShellSource
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.service.ThreadAddress

/**
 * A conversation that was asked for from outside, until it is on screen or it is clear that it will not be. It never
 * looks at a number without its computer, because all computers number their threads alike.
 */
class Entry {
    sealed interface Step {
        /** Nobody asked, or the computer has not said yet what it has. */
        data object Wait : Step
        data class Switch(val to: ThreadAddress) : Step
        data class Open(val thread: ThreadInfo) : Step
        data class Refuse(val why: String) : Step
    }

    private var wanted: ThreadAddress? = null

    fun ask(at: ThreadAddress) {
        wanted = at
    }

    /** The person went somewhere else in the meantime. */
    fun drop() {
        wanted = null
    }

    /** What to do now. An answer that ends it comes once. */
    fun next(st: UiState): Step {
        val at = wanted ?: return Step.Wait
        if (st.hosts.none { it.id == at.hostId }) {
            return end(Step.Refuse("This phone is no longer paired with the computer of that conversation."))
        }
        if (st.activeHost?.id != at.hostId) return Step.Switch(at)
        val thread = st.threads[at.threadId]
        return when {
            thread != null -> end(Step.Open(thread))
            st.shell == ShellSource.Live -> end(Step.Refuse("That conversation is not on ${st.activeHost.label} any more."))
            else -> Step.Wait
        }
    }

    private fun end(step: Step): Step {
        wanted = null
        return step
    }
}
