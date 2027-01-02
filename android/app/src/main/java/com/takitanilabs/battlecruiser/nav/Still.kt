package com.takitanilabs.battlecruiser.nav

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/**
 * Keeps a list as it is while somebody has a finger on it or it still moves, and for a moment after that. What came in
 * the meantime is shown then, and only the latest of it.
 */
class Still<T>(first: T, private val scope: CoroutineScope, private val quietMs: Long = 300L) {
    private val _shown = MutableStateFlow(first)
    val shown: StateFlow<T> = _shown.asStateFlow()

    private var pending: T? = null
    private val holders = HashSet<Any>()
    private var quiet: Job? = null

    val holds: Boolean get() = holders.isNotEmpty() || quiet?.isActive == true

    fun offer(value: T) {
        if (value === _shown.value) {
            pending = null
        } else if (holds) {
            pending = value
        } else {
            _shown.value = value
        }
    }

    /** For a change that the person asked for. */
    fun replace(value: T) {
        pending = null
        _shown.value = value
    }

    /** A finger, or a list that scrolls. Each of them holds until it lets go itself. */
    fun hold(by: Any, holds: Boolean) {
        val changed = if (holds) holders.add(by) else holders.remove(by)
        if (!changed) return
        quiet?.cancel()
        quiet = null
        if (holders.isNotEmpty()) return
        quiet = scope.launch {
            delay(quietMs)
            quiet = null
            pending?.let { _shown.value = it }
            pending = null
        }
    }

    /** The list is gone, so nothing holds it any more. */
    fun release() {
        holders.clear()
        quiet?.cancel()
        quiet = null
        pending?.let { _shown.value = it }
        pending = null
    }
}
