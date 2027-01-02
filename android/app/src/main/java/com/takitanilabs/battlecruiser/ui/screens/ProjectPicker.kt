package com.takitanilabs.battlecruiser.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AllInbox
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.nav.ProjectEntry
import com.takitanilabs.battlecruiser.nav.findProjects
import com.takitanilabs.battlecruiser.ui.components.AppSheet
import com.takitanilabs.battlecruiser.ui.components.HoldWhileScrolling
import com.takitanilabs.battlecruiser.ui.components.ProjectSwatch
import com.takitanilabs.battlecruiser.ui.components.SearchField
import com.takitanilabs.battlecruiser.ui.components.TabularNumbers
import com.takitanilabs.battlecruiser.ui.components.Touch
import com.takitanilabs.battlecruiser.ui.components.WaitingCount
import com.takitanilabs.battlecruiser.ui.components.current
import com.takitanilabs.battlecruiser.ui.components.holding
import com.takitanilabs.battlecruiser.ui.components.rememberStill
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Every project the computer knows. `none` is the choice of no single project, which means another thing on each side. */
@Composable
fun ProjectPicker(
    live: NavIndex,
    selected: Long?,
    none: String,
    counts: Boolean,
    onSelect: (Long?) -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val haptics = LocalHapticFeedback.current
    val still = rememberStill(live)
    val index = still.current()
    val field = rememberTextFieldState()
    val query = field.text.toString()
    var shown by remember { mutableStateOf("" to index.picker) }
    LaunchedEffect(index, query) {
        shown = query to withContext(Dispatchers.Default) { findProjects(index.picker, query) }
    }
    val projects = shown.second
    val active = remember(projects) { projects.indexOfFirst { it.open == 0 }.let { if (it < 0) projects.size else it } }
    val quiet = projects.size - active
    val first = if (shown.first.isBlank()) 1 else 0
    val list = rememberLazyListState()
    LaunchedEffect(shown.first) { list.scrollToItem(0) }
    HoldWhileScrolling(still, list)

    AppSheet(
        title = "Projects",
        onDismiss = onDismiss,
        trailing = {
            Text(Formatter.count(index.picker.size), color = palette.text3, fontSize = 14.sp, style = TabularNumbers)
        },
    ) { sheet ->
        fun choose(id: Long?) {
            if (id != null && !live.knows(id)) return
            if (id != selected) haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
            onSelect(id)
            sheet.close()
        }
        SearchField(
            state = field,
            hint = "Search by name or path",
            onFocus = { if (it) sheet.grow() },
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
        )
        LazyColumn(
            state = list,
            modifier = Modifier
                .fillMaxWidth()
                .fillMaxHeight()
                .padding(top = 4.dp)
                .holding(still),
            contentPadding = PaddingValues(bottom = 24.dp),
        ) {
            if (first == 1) {
                item(key = -1L, contentType = 0) {
                    NoneRow(none, if (counts) live else null, selected == null) { choose(null) }
                }
            }
            items(active, key = { projects[it].id }, contentType = { 1 }) { at ->
                val entry = projects[at]
                ProjectRow(entry, live.projects[entry.id] ?: entry, selected == entry.id, query, counts) { choose(entry.id) }
            }
            if (quiet > 0) {
                item(key = -2L, contentType = 2) {
                    Text(
                        text = "No open threads",
                        color = palette.text2,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp)
                            .semantics { heading() },
                    )
                }
            }
            items(quiet, key = { projects[active + it].id }, contentType = { 1 }) { at ->
                val entry = projects[active + at]
                ProjectRow(entry, live.projects[entry.id] ?: entry, selected == entry.id, query, counts) { choose(entry.id) }
            }
            if (projects.isEmpty()) {
                item(key = -3L, contentType = 3) {
                    Text(
                        text = if (query.isBlank()) "The computer has no projects yet." else "No project matches \"${query.trim()}\".",
                        color = palette.text2,
                        fontSize = 14.sp,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 24.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun NoneRow(name: String, live: NavIndex?, selected: Boolean, onClick: () -> Unit) {
    PickerRow(
        spoken = name,
        selected = selected,
        onClick = onClick,
        mark = {
            Icon(
                imageVector = Icons.Rounded.AllInbox,
                contentDescription = null,
                tint = BattlecruiserTheme.palette.text2,
                modifier = Modifier.size(18.dp),
            )
        },
        name = name,
        path = null,
        wholePath = false,
        quiet = false,
        open = live?.counts?.open ?: 0,
        waiting = live?.counts?.waiting ?: 0,
    )
}

@Composable
private fun ProjectRow(
    entry: ProjectEntry,
    live: ProjectEntry,
    selected: Boolean,
    query: String,
    counts: Boolean,
    onClick: () -> Unit,
) {
    val path = remember(entry, query) { entry.path.takeIf { it.isNotEmpty() && (query.isNotBlank() || entry.needsPath) } }
    PickerRow(
        spoken = listOfNotNull(
            entry.name,
            path,
            if (live.open == 0) "no open threads" else "${Formatter.count(live.open)} open",
            if (live.waiting > 0) "${Formatter.count(live.waiting)} waiting for you" else null,
        ).joinToString(", "),
        selected = selected,
        onClick = onClick,
        mark = { ProjectSwatch(entry.id, size = 10.dp) },
        name = entry.name,
        path = path,
        wholePath = entry.sharesName,
        quiet = entry.open == 0,
        open = if (counts) live.open else 0,
        waiting = if (counts) live.waiting else 0,
    )
}

private val ProjectEntry.needsPath: Boolean
    get() = sharesName || Formatter.fold(path.trimEnd('/').substringAfterLast('/')) != Formatter.fold(name)

@Composable
private fun PickerRow(
    spoken: String,
    selected: Boolean,
    onClick: () -> Unit,
    mark: @Composable () -> Unit,
    name: String,
    path: String?,
    /** Only the path tells this one from another project, so none of it is cut off. */
    wholePath: Boolean,
    quiet: Boolean,
    open: Int,
    waiting: Int,
) {
    val palette = BattlecruiserTheme.palette
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(if (selected) palette.selected else Color.Transparent)
            .clickable(onClick = onClick)
            .clearAndSetSemantics {
                contentDescription = spoken
                role = Role.Button
                this.selected = selected
                onClick { onClick(); true }
            }
            .heightIn(min = Touch)
            .padding(horizontal = 16.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.width(28.dp)) { mark() }
        Column(Modifier.weight(1f)) {
            Text(
                text = name,
                color = if (quiet) palette.text2 else palette.text,
                fontSize = 15.sp,
                lineHeight = 20.sp,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (path != null) {
                Text(
                    text = path,
                    color = palette.text3,
                    fontSize = 12.sp,
                    lineHeight = 16.sp,
                    maxLines = if (wholePath) Int.MAX_VALUE else 1,
                    overflow = if (wholePath) TextOverflow.Clip else TextOverflow.StartEllipsis,
                )
            }
        }
        Row(
            modifier = Modifier.padding(start = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            WaitingCount(waiting)
            if (open > 0) {
                Text(Formatter.count(open), color = palette.text3, fontSize = 13.sp, style = TabularNumbers, maxLines = 1)
            }
            if (selected) {
                Icon(Icons.Rounded.Check, contentDescription = null, tint = palette.focus, modifier = Modifier.size(18.dp))
            }
        }
    }
}
