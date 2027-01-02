package com.takitanilabs.battlecruiser.ui.screens

import android.os.SystemClock
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.rounded.Bedtime
import androidx.compose.material.icons.rounded.BedtimeOff
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Inventory2
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.nav.CloseQuestion
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.nav.Standing
import com.takitanilabs.battlecruiser.nav.ThreadNotice
import com.takitanilabs.battlecruiser.nav.standing
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.ui.components.AppSheet
import com.takitanilabs.battlecruiser.ui.components.BarButton
import com.takitanilabs.battlecruiser.ui.components.StatusMark
import com.takitanilabs.battlecruiser.ui.components.ThreadMeta
import com.takitanilabs.battlecruiser.ui.components.Touch
import com.takitanilabs.battlecruiser.ui.components.rememberMinute
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.InterFontFamily

/** What can be done with one thread. A long press on its row or tab opens it, and a tap on the title of a conversation. */
@Composable
fun ThreadMenu(
    thread: ThreadInfo,
    index: NavIndex,
    connected: Boolean,
    busy: Boolean,
    onSnooze: () -> Unit,
    onUnsnooze: () -> Unit,
    onClose: () -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val now = rememberMinute()
    val badge = Formatter.badge(thread, now)
    val standing = thread.standing
    var details by rememberSaveable { mutableStateOf(false) }
    val open = details || standing == Standing.Closed
    AppSheet(
        onDismiss = onDismiss,
        head = {
            Box(Modifier.width(20.dp)) { StatusMark(badge.mark, size = 16.dp) }
            Column(Modifier.weight(1f).padding(vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = thread.title.ifBlank { "Untitled" },
                    color = palette.text,
                    fontSize = 16.sp,
                    lineHeight = 22.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = if (open) Int.MAX_VALUE else 2,
                    overflow = TextOverflow.Ellipsis,
                )
                ThreadMeta(
                    thread = thread,
                    word = badge.word,
                    mark = badge.mark,
                    projectName = index.projectName(thread.project),
                    account = index.accounts[thread.config.account].orEmpty(),
                    engine = index.engines[thread.config.account].orEmpty(),
                )
            }
        },
    ) { sheet ->
        Column(
            Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(bottom = 12.dp),
        ) {
            val why = when {
                standing == Standing.Closed -> "This thread is closed. A message opens it again."
                !connected -> "Not connected to the computer, so it cannot be snoozed or closed now."
                busy -> "Waiting for the computer."
                else -> null
            }
            if (why != null) {
                Text(
                    text = why,
                    color = palette.text2,
                    fontSize = 14.sp,
                    lineHeight = 20.sp,
                    modifier = Modifier.padding(start = 44.dp, end = 16.dp, top = 8.dp, bottom = 4.dp),
                )
            }
            Box(Modifier.padding(top = 8.dp).fillMaxWidth().heightIn(min = 1.dp, max = 1.dp).background(palette.line))
            val can = connected && !busy
            when (standing) {
                Standing.Open -> MenuRow(
                    Icons.Rounded.Bedtime,
                    "Snooze",
                    "Out of the way until it asks something new",
                    can,
                ) {
                    onSnooze()
                    sheet.close()
                }
                Standing.Snoozed -> MenuRow(Icons.Rounded.BedtimeOff, "Unsnooze", "Back in the open list", can) {
                    onUnsnooze()
                    sheet.close()
                }
                Standing.Closed -> {}
            }
            if (standing != Standing.Closed) {
                MenuRow(Icons.Rounded.Inventory2, "Close", "Ends the agent and deletes nothing", can) {
                    onClose()
                    sheet.close()
                }
                MenuRow(
                    icon = Icons.Outlined.Info,
                    title = "Details",
                    about = null,
                    enabled = true,
                    expanded = details,
                ) {
                    details = !details
                    if (details) sheet.grow()
                }
            }
            if (open) ThreadDetails(thread, index, now)
        }
    }
}

@Composable
private fun MenuRow(
    icon: ImageVector,
    title: String,
    about: String?,
    enabled: Boolean,
    expanded: Boolean? = null,
    onClick: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val faded = palette.text3.copy(alpha = 0.6f)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics(mergeDescendants = true) {
                if (expanded != null) stateDescription = if (expanded) "Expanded" else "Collapsed"
            }
            .heightIn(min = 56.dp)
            .padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.width(28.dp)) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = if (enabled) palette.text2 else faded,
                modifier = Modifier.size(18.dp),
            )
        }
        Column(Modifier.weight(1f)) {
            Text(
                text = title,
                color = if (enabled) palette.text else faded,
                fontSize = 15.sp,
                lineHeight = 20.sp,
                fontWeight = FontWeight.Medium,
            )
            if (about != null) {
                Text(
                    text = about,
                    color = if (enabled) palette.text2 else faded,
                    fontSize = 13.sp,
                    lineHeight = 18.sp,
                )
            }
        }
        if (expanded != null) {
            Icon(
                imageVector = if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                contentDescription = null,
                tint = palette.text3,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

@Composable
private fun ThreadDetails(thread: ThreadInfo, index: NavIndex, now: Long) {
    val palette = BattlecruiserTheme.palette
    val project = index.projects[thread.project]
    SelectionContainer {
        Column(
            modifier = Modifier.padding(start = 44.dp, end = 16.dp, top = 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Fact("Project", project?.name ?: index.projectName(thread.project))
            project?.path?.takeIf { it.isNotEmpty() }?.let { Fact("Folder", it) }
            index.accounts[thread.config.account]?.takeIf { it.isNotEmpty() }?.let { Fact("Account", it) }
            thread.branch?.let { Fact("Branch", it) }
            val state = Formatter.badge(thread, now).let { badge ->
                listOf(badge.word.ifEmpty { "Quiet" }, badge.time).filter { it.isNotEmpty() }.joinToString(", ")
            }
            Fact("State", state)
            index.parentOf(thread)?.let { Fact("Opened by", it.title.ifBlank { "Untitled" }) }
            if (thread.highlights.isNotEmpty() || thread.highlightsMore > 0) {
                Text(
                    text = "Highlights",
                    color = palette.text2,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(top = 4.dp),
                )
            }
            for (highlight in thread.highlights) {
                Text(highlight.text, color = palette.text, fontSize = 14.sp, lineHeight = 20.sp)
            }
            if (thread.highlightsMore > 0) {
                Text(
                    text = "${Formatter.counted(thread.highlightsMore, "older highlight")} on the computer",
                    color = palette.text3,
                    fontSize = 13.sp,
                )
            }
        }
    }
}

@Composable
private fun Fact(name: String, value: String) {
    val palette = BattlecruiserTheme.palette
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(name, color = palette.text3, fontSize = 13.sp, lineHeight = 20.sp, modifier = Modifier.width(76.dp))
        Text(value, color = palette.text, fontSize = 14.sp, lineHeight = 20.sp, modifier = Modifier.weight(1f))
    }
}

/** In the words of the computer, which knows what runs. */
@Composable
fun CloseDialog(question: CloseQuestion, onClose: (CloseQuestion) -> Unit, onKeep: (CloseQuestion) -> Unit) {
    val palette = BattlecruiserTheme.palette
    // The second tap on a question before this one is no answer to this one.
    val shownAt = remember { SystemClock.elapsedRealtime() }
    AlertDialog(
        onDismissRequest = { onKeep(question) },
        containerColor = palette.raised,
        shape = RoundedCornerShape(20.dp),
        title = {
            Text(
                text = "Close \"${question.title.ifBlank { "Untitled" }}\"?",
                color = palette.text,
                fontFamily = InterFontFamily,
                fontSize = 18.sp,
                lineHeight = 24.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 4,
                overflow = TextOverflow.Ellipsis,
            )
        },
        text = { Text(question.words, color = palette.text2, fontSize = 15.sp, lineHeight = 22.sp) },
        confirmButton = {
            TextButton(
                onClick = { if (SystemClock.elapsedRealtime() - shownAt >= 400L) onClose(question) },
                modifier = Modifier.heightIn(min = Touch),
            ) {
                Text("Close anyway", color = palette.fault, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            }
        },
        dismissButton = {
            TextButton(onClick = { onKeep(question) }, modifier = Modifier.heightIn(min = Touch)) {
                Text("Keep it open", color = palette.text, fontSize = 15.sp)
            }
        },
    )
}

/** Says what just happened. `ThreadActions` takes it away. */
@Composable
fun NoticeBar(
    notice: ThreadNotice?,
    connected: Boolean,
    onUndo: (ThreadNotice) -> Unit,
    onLinks: () -> Unit,
    onDismiss: (ThreadNotice) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (notice == null) return
    val palette = BattlecruiserTheme.palette
    val shape = RoundedCornerShape(14.dp)
    Row(
        modifier = modifier
            .padding(horizontal = 12.dp, vertical = 8.dp)
            .widthIn(max = 560.dp)
            .fillMaxWidth()
            .shadow(6.dp, shape)
            .clip(shape)
            .background(palette.raised)
            .border(1.dp, palette.edge, shape)
            .heightIn(min = 52.dp)
            .padding(start = 16.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = notice.text,
            color = palette.text,
            fontSize = 14.sp,
            lineHeight = 19.sp,
            modifier = Modifier
                .weight(1f)
                .padding(vertical = 10.dp)
                .semantics { liveRegion = LiveRegionMode.Polite },
        )
        if (notice.undo != null || notice.links) {
            val enabled = connected || notice.links
            Box(
                modifier = Modifier
                    .clip(RoundedCornerShape(10.dp))
                    .clickable(enabled = enabled, role = Role.Button) {
                        if (notice.links) {
                            onDismiss(notice)
                            onLinks()
                        } else {
                            onUndo(notice)
                        }
                    }
                    .heightIn(min = Touch)
                    .widthIn(min = Touch)
                    .background(Color.Transparent)
                    .padding(horizontal = 12.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = if (notice.links) "Show" else "Undo",
                    color = if (enabled) palette.link else palette.text3,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                )
            }
        }
        BarButton(Icons.Rounded.Close, "Dismiss", onClick = { onDismiss(notice) })
    }
}
