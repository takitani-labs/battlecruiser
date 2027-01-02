package com.takitanilabs.battlecruiser.ui.components

import androidx.compose.foundation.gestures.ScrollableState
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.input.pointer.util.addPointerInputChange
import androidx.compose.ui.unit.dp
import com.takitanilabs.battlecruiser.nav.Anchor
import com.takitanilabs.battlecruiser.nav.ListPosition
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.nav.NavRow
import com.takitanilabs.battlecruiser.nav.Still
import com.takitanilabs.battlecruiser.nav.swipeStep

/** The index that the order and the texts of a list come from. Marks and counts come from the newest one. */
@Composable
fun rememberStill(index: NavIndex): Still<NavIndex> {
    val scope = rememberCoroutineScope()
    val still = remember(index.host, index.ready) { Still(index, scope) }
    SideEffect { still.offer(index) }
    DisposableEffect(still) { onDispose { still.release() } }
    return still
}

@Composable
fun Still<NavIndex>.current(): NavIndex {
    val index by shown.collectAsState()
    return index
}

/** As long as a finger is on it, whatever the finger does. */
fun Modifier.holding(still: Still<*>): Modifier = pointerInput(still) {
    val finger = Any()
    try {
        awaitPointerEventScope {
            while (true) {
                val event = awaitPointerEvent(PointerEventPass.Initial)
                still.hold(finger, event.changes.any { it.pressed })
            }
        }
    } finally {
        still.hold(finger, false)
    }
}

@Composable
fun HoldWhileScrolling(still: Still<*>, state: ScrollableState) {
    LaunchedEffect(still, state) {
        try {
            snapshotFlow { state.isScrollInProgress }.collect { still.hold(state, it) }
        } finally {
            still.hold(state, false)
        }
    }
}

/** Keeps the place in a list whose rows were moved by something else than the finger. */
@Composable
fun KeepPlace(state: LazyListState, rows: List<NavRow>) {
    val before = remember(state) { arrayOf(rows) }
    SideEffect {
        val old = before[0]
        if (old === rows) return@SideEffect
        before[0] = rows
        if (old.isEmpty()) return@SideEffect
        val place = ListPosition(state.firstVisibleItemIndex, state.firstVisibleItemScrollOffset)
        val to = Anchor(old, place).find(rows)
        state.requestScrollToItem(to.index, to.offset)
    }
}

/**
 * Follows a horizontal drag. `onEnd` gets 1 for the next one, -1 for the previous one and 0 when nothing was asked for.
 * A gesture that the system takes over, as for going back, asks for nothing.
 */
fun Modifier.swipes(
    key: Any?,
    onStart: () -> Unit = {},
    onDrag: (Float) -> Unit,
    onEnd: (Int) -> Unit,
): Modifier = pointerInput(key) {
    val tracker = VelocityTracker()
    var offset = 0f
    detectHorizontalDragGestures(
        onDragStart = {
            tracker.resetTracking()
            offset = 0f
            onStart()
        },
        onDragEnd = {
            val velocity = tracker.calculateVelocity().x
            onEnd(swipeStep(offset, size.width.toFloat(), velocity, 500.dp.toPx(), viewConfiguration.touchSlop))
        },
        onDragCancel = { onEnd(0) },
        onHorizontalDrag = { change, amount ->
            tracker.addPointerInputChange(change)
            offset += amount
            change.consume()
            onDrag(offset)
        },
    )
}
