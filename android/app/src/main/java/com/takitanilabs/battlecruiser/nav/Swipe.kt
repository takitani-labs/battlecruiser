package com.takitanilabs.battlecruiser.nav

import kotlin.math.abs

/**
 * What a horizontal drag asks for when the finger lifts: 1 for the next one, -1 for the previous one, 0 for nothing.
 * `offset` and `velocity` are negative to the left. A fling back takes the drag back.
 */
fun swipeStep(offset: Float, width: Float, velocity: Float, flingVelocity: Float, slop: Float): Int {
    if (width <= 0f || offset == 0f) return 0
    val forward = offset < 0f
    val flung = abs(velocity) >= flingVelocity
    val along = (velocity < 0f) == forward
    return when {
        flung && !along -> 0
        flung && abs(offset) >= slop -> if (forward) 1 else -1
        abs(offset) >= width / 3f -> if (forward) 1 else -1
        else -> 0
    }
}

/**
 * The place in `order` of the neighbour of `current`, where null stands for all projects. A project that is not in there
 * stands after the last one: there is one before it and none after it.
 */
fun neighbourPlace(order: List<Long?>, current: Long?, step: Int): Int? {
    val at = order.indexOf(current).let { if (it < 0) order.size else it }
    return (at + step).takeIf { step != 0 && it in order.indices }
}

/**
 * The conversations around `current` when a drag began. One that is put away before the finger lifts makes the drag lead
 * nowhere, and not to the one that took its place.
 */
class Neighbours(private val tabs: List<Tab>, private val current: Long) {
    fun at(step: Int, now: NavIndex, shown: Long): Long? =
        neighbourTab(tabs, current, step)?.takeIf { shown == current && now.threads[it]?.isOpen == true }
}

/** For a conversation without a tab, forward is the first one and backward the last. */
fun neighbourTab(tabs: List<Tab>, current: Long, step: Int): Long? {
    if (step == 0 || tabs.isEmpty()) return null
    val at = tabs.indexOfFirst { it.id == current }
    if (at < 0) return if (step > 0) tabs.first().id else tabs.last().id
    return tabs.getOrNull(at + step)?.id
}
