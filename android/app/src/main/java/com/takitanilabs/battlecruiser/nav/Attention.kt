package com.takitanilabs.battlecruiser.nav

import androidx.compose.runtime.Immutable

/** Where one tap on the attention button leads. */
@Immutable
data class NextThread(
    val id: Long,
    /** False when nobody else waits and this is only the neighbour. */
    val attention: Boolean,
    /** It asks something, so its card has to be in view. */
    val asks: Boolean,
)

/** `Threads::step` of the window, forward and in its mode "Needs attention". */
class Attention {
    private var selected: Long? = null
    private var tier: Int? = null
    private var cycled = false

    /** What is selected now and why. By hand the cycle starts again; a step goes on with it. */
    fun select(id: Long?, index: NavIndex, byStep: Boolean) {
        if (id == selected && !byStep) return
        selected = id
        tier = tierOf(index)
        cycled = byStep
    }

    /** To call with every new index: a thread that matters less than before starts the cycle again. */
    fun update(index: NavIndex) {
        val now = tierOf(index)
        val before = tier
        if (before != null && (now == null || now > before)) cycled = false
        tier = now
    }

    private fun tierOf(index: NavIndex): Int? = selected?.let { index.threads[it]?.attentionTier }

    /** `neighbour` finds the open thread after this one, for when nothing else waits. */
    fun next(index: NavIndex, neighbour: (Long?) -> Long?): NextThread? {
        val candidates = index.attention
        val current = selected
        if (candidates.none { it != current }) {
            val id = neighbour(current)
            return if (id == null || id == current) null else NextThread(id, attention = false, asks = false)
        }
        fun tier(id: Long) = index.threads[id]?.attentionTier ?: 1
        val at = candidates.indexOf(current)
        val id = when {
            at < 0 -> candidates.first()
            !cycled && tier(candidates.first()) < tier(candidates[at]) -> candidates.first()
            else -> candidates[(at + 1) % candidates.size]
        }
        return NextThread(id, attention = true, asks = tier(id) == 0)
    }
}

/** The first thread after `at`, around the end. `thread` says which one is at a place, if any. It makes no list. */
internal inline fun threadAfter(at: Int, size: Int, thread: (Int) -> Long?): Long? {
    for (step in 1..size) thread((at + step) % size)?.let { return it }
    return null
}
