package com.takitanilabs.battlecruiser.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.model.ThreadBadge
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.nav.NavRow
import com.takitanilabs.battlecruiser.nav.Section
import com.takitanilabs.battlecruiser.nav.Standing
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme

@Immutable
data class RowActions(
    val onOpen: (Long) -> Unit,
    val onMenu: (Long) -> Unit,
    val onDisclose: (Standing) -> Unit,
)

/**
 * One row of Home or of the switcher. `index` is the one that holds still under a finger and says where the row is and
 * what it reads. `live` is the newest and gives the mark, the state and the counts, which never change its height.
 */
@Composable
fun NavRowView(
    row: NavRow,
    index: NavIndex,
    live: NavIndex,
    project: Long?,
    current: Long?,
    now: Long,
    divided: Boolean,
    actions: RowActions,
) {
    when (row) {
        NavRow.Empty -> {}
        is NavRow.Heading -> SectionHeading(row.group, live.listing(project).counts)
        is NavRow.Context -> ParentLabel(index.threads[row.parent]?.title.orEmpty())
        is NavRow.Disclosure -> DisclosureRow(row) { actions.onDisclose(row.standing) }
        is NavRow.Thread -> {
            val shown = index.threads[row.id] ?: return
            val state = live.threads[row.id] ?: shown
            ThreadRow(
                thread = shown,
                badge = remember(state, now) { Formatter.badge(state, now) },
                row = row,
                projectName = if (project == null) index.projectName(shown.project) else null,
                account = index.accounts[shown.config.account].orEmpty(),
                engine = index.engines[shown.config.account].orEmpty(),
                current = row.id == current,
                divided = divided,
                onOpen = { actions.onOpen(row.id) },
                onMenu = { actions.onMenu(row.id) },
            )
        }
    }
}

@Composable
private fun SectionHeading(group: Int, counts: IntArray) {
    val palette = BattlecruiserTheme.palette
    val section = Section.entries.getOrNull(group)
    val title = section?.title ?: if (group == NavRow.GROUP_SNOOZED) "Snoozed" else "Closed"
    val count = section?.let { counts[it.ordinal] }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp)
            .semantics(mergeDescendants = true) { heading() },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = title,
            color = if (section == Section.NeedsYou) palette.ask else palette.text2,
            fontSize = 13.sp,
            fontWeight = FontWeight.SemiBold,
        )
        if (count != null) {
            Text(Formatter.count(count), color = palette.text3, fontSize = 13.sp, style = TabularNumbers)
        }
    }
}

/** Not a row of its own: the thread it names stands in another section. */
@Composable
private fun ParentLabel(title: String) {
    val palette = BattlecruiserTheme.palette
    val shown = title.ifBlank { "Untitled" }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 16.dp, end = 16.dp, top = 8.dp)
            .clearAndSetSemantics { contentDescription = "Opened by $shown" },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("Opened by ", color = palette.text3, fontSize = 12.sp, maxLines = 1)
        Text(
            text = shown,
            color = palette.text2,
            fontSize = 12.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun DisclosureRow(row: NavRow.Disclosure, onClick: () -> Unit) {
    val palette = BattlecruiserTheme.palette
    val name = if (row.standing == Standing.Snoozed) "Snoozed" else "Closed"
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp)
            .drawBehind { drawRect(palette.line, size = Size(size.width, 1.dp.toPx())) }
            .clickable(role = Role.Button, onClick = onClick)
            .semantics(mergeDescendants = true) { stateDescription = if (row.open) "Expanded" else "Collapsed" }
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        StatusMark(if (row.standing == Standing.Snoozed) MarkKind.Snoozed else MarkKind.Closed, size = 16.dp)
        Text(
            text = "$name (${Formatter.count(row.count)})",
            color = palette.text2,
            fontSize = 14.sp,
            fontWeight = FontWeight.Medium,
            modifier = Modifier.weight(1f),
        )
        Icon(
            imageVector = if (row.open) Icons.Rounded.ExpandMore else Icons.Rounded.ChevronRight,
            contentDescription = null,
            tint = palette.text3,
            modifier = Modifier.size(20.dp),
        )
    }
}

@Composable
private fun ThreadRow(
    thread: ThreadInfo,
    badge: ThreadBadge,
    row: NavRow.Thread,
    projectName: String?,
    account: String,
    engine: String,
    current: Boolean,
    divided: Boolean,
    onOpen: () -> Unit,
    onMenu: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val haptics = LocalHapticFeedback.current
    val waits = badge.mark == MarkKind.Approval || badge.mark == MarkKind.Question
    val edge = when {
        current -> palette.focus
        waits -> palette.ask
        else -> Color.Transparent
    }
    val title = thread.title.ifBlank { "Untitled" }
    val word = badge.word
    val menu = {
        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
        onMenu()
    }
    val spoken = listOfNotNull(
        title,
        word.ifEmpty { null },
        badge.time.ifEmpty { null },
        projectName?.let { "project $it" },
        account.ifEmpty { null },
        thread.branch?.let { "branch $it" },
        "opened by another agent".takeIf { row.nested },
    ).joinToString(", ")
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(if (current) palette.selected else Color.Transparent)
            .drawBehind {
                if (divided) {
                    val line = 1.dp.toPx()
                    val from = (if (row.nested) 68.dp else 44.dp).toPx()
                    drawRect(palette.line, Offset(from, size.height - line), Size(size.width - from, line))
                }
                drawRect(edge, size = Size(3.dp.toPx(), size.height))
                if (row.nested) {
                    val x = 23.5.dp.toPx()
                    val y = 21.dp.toPx()
                    val stroke = 1.5.dp.toPx()
                    drawLine(palette.edge, Offset(x, 0f), Offset(x, if (row.last) y else size.height), stroke)
                    drawLine(palette.edge, Offset(x, y), Offset(x + 10.dp.toPx(), y), stroke)
                }
            }
            .combinedClickable(onClick = onOpen, onLongClick = menu, onLongClickLabel = "Snooze, close or details")
            .clearAndSetSemantics {
                contentDescription = spoken
                role = Role.Button
                selected = current
                onClick("Open") { onOpen(); true }
                onLongClick("Snooze, close or details") { menu(); true }
            }
            .heightIn(min = 56.dp)
            .padding(start = if (row.nested) 40.dp else 16.dp, end = 16.dp, top = 11.dp, bottom = 11.dp),
    ) {
        Box(Modifier.width(28.dp).padding(top = 2.dp)) { StatusMark(badge.mark, size = 16.dp) }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    text = title,
                    color = if (badge.mark == MarkKind.Snoozed || badge.mark == MarkKind.Closed) palette.text2 else palette.text,
                    fontSize = 15.sp,
                    lineHeight = 20.sp,
                    fontWeight = if (badge.bold || waits) FontWeight.SemiBold else FontWeight.Normal,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = badge.time,
                    color = palette.text3,
                    fontSize = 12.sp,
                    lineHeight = 20.sp,
                    style = TabularNumbers,
                    maxLines = 1,
                )
            }
            ThreadMeta(thread, word, badge.mark, projectName, account, engine)
            thread.highlights.firstOrNull()?.let { newest ->
                Text(
                    text = newest.text,
                    color = palette.text3,
                    fontSize = 13.sp,
                    lineHeight = 18.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}
