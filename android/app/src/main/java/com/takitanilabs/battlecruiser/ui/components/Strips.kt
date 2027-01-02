package com.takitanilabs.battlecruiser.ui.components

import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selectableGroup
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.nav.Still
import com.takitanilabs.battlecruiser.nav.Tab
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme

/** All, then the projects with open threads. A project that is shown and has none has no tab. */
@Composable
fun ProjectStrip(
    /** Also for the counts, because a tab that grows would move the others away from under a finger. */
    index: NavIndex,
    still: Still<NavIndex>,
    selected: Long?,
    state: LazyListState,
    /** What the strip was brought into view for when it was left. */
    shown: Any?,
    onSelect: (Long?) -> Unit,
    modifier: Modifier = Modifier,
) {
    val strip = index.strip
    HoldWhileScrolling(still, state)
    KeepInView(state, strip to selected, if (selected == null) 0 else strip.indexOf(selected) + 1, shown)
    LazyRow(
        state = state,
        modifier = modifier
            .fillMaxWidth()
            .holding(still)
            .semantics { selectableGroup() },
        contentPadding = PaddingValues(horizontal = 4.dp),
    ) {
        item(key = -1L, contentType = 0) {
            val waiting = index.counts.waiting
            StripTab(
                spoken = spokenProject("All projects", waiting),
                selected = selected == null,
                onClick = { onSelect(null) },
            ) {
                StripName("All", selected == null)
                WaitingCount(waiting)
            }
        }
        items(count = strip.size, key = { strip[it] }, contentType = { 1 }) { at ->
            val id = strip[at]
            val name = index.projectName(id)
            val waiting = index.projects[id]?.waiting ?: 0
            StripTab(
                spoken = spokenProject(name, waiting),
                selected = selected == id,
                onClick = { onSelect(id) },
            ) {
                ProjectSwatch(id)
                StripName(name, selected == id)
                WaitingCount(waiting)
            }
        }
    }
}

private fun spokenProject(name: String, waiting: Int): String =
    if (waiting > 0) "$name, ${Formatter.count(waiting)} waiting for you" else name

/** The open threads of one project in the order they were started. */
@Composable
fun ConversationStrip(
    tabs: List<Tab>,
    /** Also for the marks, which make a tab wider. */
    index: NavIndex,
    still: Still<NavIndex>,
    selected: Long,
    now: Long,
    onSelect: (Long) -> Unit,
    onMenu: (Long) -> Unit,
    modifier: Modifier = Modifier,
) {
    val at = tabs.indexOfFirst { it.id == selected }
    val project = index.threads[selected]?.project
    val state = remember(project) { LazyListState((at - 1).coerceAtLeast(0)) }
    val haptics = LocalHapticFeedback.current
    HoldWhileScrolling(still, state)
    KeepInView(state, tabs to selected, at)
    LazyRow(
        state = state,
        modifier = modifier
            .fillMaxWidth()
            .holding(still)
            .semantics { selectableGroup() },
        contentPadding = PaddingValues(horizontal = 4.dp),
    ) {
        items(count = tabs.size, key = { tabs[it].id }, contentType = { if (tabs[it].nested) 1 else 0 }) { i ->
            val tab = tabs[i]
            val thread = index.threads[tab.id] ?: return@items
            val title = thread.title.ifBlank { "Untitled" }
            val badge = remember(thread, now) { Formatter.badge(thread, now) }
            val line = BattlecruiserTheme.palette.edge
            StripTab(
                spoken = listOfNotNull(
                    title,
                    badge.word.ifEmpty { null },
                    "opened by another agent".takeIf { tab.nested },
                ).joinToString(", "),
                selected = tab.id == selected,
                onClick = { onSelect(tab.id) },
                onMenu = {
                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                    onMenu(tab.id)
                },
                modifier = if (!tab.nested) Modifier else Modifier.drawBehind {
                    val stroke = 1.5.dp.toPx()
                    val y = size.height / 2
                    val x = 6.dp.toPx()
                    drawLine(line, Offset(x, y - 9.dp.toPx()), Offset(x, y), stroke)
                    drawLine(line, Offset(x, y), Offset(x + 8.dp.toPx(), y), stroke)
                },
                start = if (tab.nested) 20.dp else 12.dp,
            ) {
                StatusMark(badge.mark, size = 14.dp)
                StripName(title, tab.id == selected, Modifier.widthIn(max = 168.dp), strong = badge.bold)
            }
        }
    }
}

@Composable
private fun StripName(name: String, selected: Boolean, modifier: Modifier = Modifier, strong: Boolean = false) {
    val palette = BattlecruiserTheme.palette
    Text(
        text = name,
        color = if (selected || strong) palette.text else palette.text2,
        fontSize = 14.sp,
        fontWeight = if (selected || strong) FontWeight.SemiBold else FontWeight.Normal,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier.widthIn(max = 220.dp),
    )
}

@Composable
private fun StripTab(
    spoken: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    start: Dp = 12.dp,
    onMenu: (() -> Unit)? = null,
    content: @Composable RowScope.() -> Unit,
) {
    val line = if (selected) BattlecruiserTheme.palette.focus else Color.Transparent
    Row(
        modifier = modifier
            .combinedClickable(
                role = Role.Tab,
                onClick = onClick,
                onLongClick = onMenu,
                onLongClickLabel = "Snooze, close or details".takeIf { onMenu != null },
            )
            .clearAndSetSemantics {
                contentDescription = spoken
                role = Role.Tab
                this.selected = selected
                onClick { onClick(); true }
                if (onMenu != null) onLongClick("Snooze, close or details") { onMenu(); true }
            }
            .drawBehind {
                val inset = 12.dp.toPx()
                val from = start.toPx()
                val height = 3.dp.toPx()
                drawRoundRect(
                    line,
                    Offset(from, size.height - height),
                    Size(size.width - from - inset, height),
                    CornerRadius(height / 2),
                )
            }
            .heightIn(min = Touch)
            .widthIn(min = Touch)
            .fillMaxHeight()
            .padding(start = start, end = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp, Alignment.CenterHorizontally),
        content = content,
    )
}

/**
 * Scrolls only when the selected tab is not wholly in view, and then puts it in the middle. `what` is the selection and
 * the order. A strip that comes back with the same ones stays where the person left it.
 */
@Composable
private fun KeepInView(state: LazyListState, what: Any, at: Int, shown: Any? = null) {
    val last = remember(state) { arrayOf(shown) }
    LaunchedEffect(state, what) {
        if (last[0] == what) return@LaunchedEffect
        last[0] = what
        if (at < 0 || state.isScrollInProgress) return@LaunchedEffect
        fun place() = state.layoutInfo.visibleItemsInfo.firstOrNull { it.index == at }
        fun start() = state.layoutInfo.viewportStartOffset
        fun end() = state.layoutInfo.viewportEndOffset
        val now = place()
        if (now != null && now.offset >= start() && now.offset + now.size <= end()) return@LaunchedEffect
        val width = now?.size ?: state.layoutInfo.visibleItemsInfo.firstOrNull()?.size ?: 0
        val middle = -((end() - start() - width) / 2).coerceAtLeast(0)
        state.animateScrollToItem(at, middle)
    }
}
