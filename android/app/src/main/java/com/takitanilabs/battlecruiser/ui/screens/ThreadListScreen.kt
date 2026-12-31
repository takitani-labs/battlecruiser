package com.takitanilabs.battlecruiser.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.runtime.snapshotFlow
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AccountTree
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.Inbox
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsOff
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.model.ThreadBadge
import com.takitanilabs.battlecruiser.net.LinkState
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState
import com.takitanilabs.battlecruiser.ui.components.StatusMark
import com.takitanilabs.battlecruiser.ui.components.colorForMark
import com.takitanilabs.battlecruiser.ui.theme.AgentIcons
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.InterFontFamily
import com.takitanilabs.battlecruiser.ui.theme.JetBrainsMonoFontFamily
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

private enum class ListFilter { All, NeedsYou, Active }

@Immutable
private data class ThreadRowModel(
    val thread: ThreadInfo,
    val projectName: String,
    val accountLabel: String,
    val engine: String,
    val badge: ThreadBadge,
)

@Immutable
private sealed interface ListEntry {
    val key: String
    val type: String

    @Immutable
    data class ProjectHeader(
        val projectId: Long,
        val name: String,
        val count: Int,
        val needsCount: Int,
        val folded: Boolean,
    ) : ListEntry {
        override val key: String = "ph_$projectId"
        override val type: String = "header"
    }

    @Immutable
    data class ThreadRow(val model: ThreadRowModel) : ListEntry {
        override val key: String = "t_${model.thread.id}"
        override val type: String = "thread"
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ThreadListScreen(
    state: UiState,
    onSelectThread: (Long) -> Unit,
    onRefresh: () -> Unit,
    onOpenInbox: () -> Unit,
    onOpenComputers: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenSettings: () -> Unit,
    onToggleGroupByProject: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val queryState = rememberTextFieldState()
    val query = queryState.text.toString()
    var filter by rememberSaveable { mutableStateOf(ListFilter.All) }
    var isRefreshing by remember { mutableStateOf(false) }
    val foldedProjects = remember { mutableStateMapOf<Long, Boolean>() }

    // Update relative ages once per minute while on screen; zero idle repaints otherwise.
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(state.threads.size) {
        while (true) {
            delay(60_000L)
            now = System.currentTimeMillis()
        }
    }

    LaunchedEffect(isRefreshing) {
        if (isRefreshing) {
            delay(600L)
            isRefreshing = false
        }
    }

    val openCounts = remember(state.threads) {
        var needs = 0
        var active = 0
        var closed = 0
        for (t in state.threads.values) {
            if (t.closed != null) {
                closed++
            } else {
                if (t.needsYou) needs++
                if (t.state is ThreadState.Working || t.state is ThreadState.Background) active++
            }
        }
        Triple(needs, active, closed)
    }

    var entries by remember { mutableStateOf<List<ListEntry>>(emptyList()) }
    var matchedCount by remember { mutableStateOf(0) }

    LaunchedEffect(
        state.threads,
        state.projects,
        state.accounts,
        query,
        filter,
        state.preferences.groupByProject,
        foldedProjects.toMap(),
        now,
    ) {
        val computed = withContext(Dispatchers.Default) {
            val foldedQuery = Formatter.fold(query.trim())
            val accountName = Formatter.accountNames(state.accounts)
            val sorted = state.threads.values.sortedWith(Formatter.threadOrder)
            val filtered = ArrayList<ThreadRowModel>(sorted.size)

            for (t in sorted) {
                if (foldedQuery.isEmpty() && t.closed != null) continue
                when (filter) {
                    ListFilter.NeedsYou -> if (!t.needsYou || t.closed != null) continue
                    ListFilter.Active -> if (t.closed != null || (t.state !is ThreadState.Working && t.state !is ThreadState.Background)) continue
                    ListFilter.All -> {}
                }
                val projectName = state.projects[t.project]?.name.orEmpty()
                val accLabel = accountName(t.config.account)
                if (foldedQuery.isNotEmpty()) {
                    val hay = Formatter.fold("${t.title} $projectName $accLabel ${t.branch.orEmpty()}")
                    if (!Formatter.matches(foldedQuery, hay)) continue
                }
                val engine = state.accounts[t.config.account]?.engine.orEmpty()
                filtered.add(
                    ThreadRowModel(
                        thread = t,
                        projectName = projectName,
                        accountLabel = accLabel,
                        engine = engine,
                        badge = Formatter.badge(t, now),
                    ),
                )
            }

            val list: List<ListEntry> = if (state.preferences.groupByProject && foldedQuery.isEmpty()) {
                val byProject = filtered.groupBy { it.thread.project }
                val projectOrder = byProject.entries.sortedWith(
                    compareByDescending<Map.Entry<Long, List<ThreadRowModel>>> { e -> e.value.any { it.thread.needsYou } }
                        .thenBy { e -> state.projects[e.key]?.name?.lowercase().orEmpty() },
                )
                buildList {
                    for ((pid, rows) in projectOrder) {
                        val name = state.projects[pid]?.name ?: "Project"
                        val folded = foldedProjects[pid] == true
                        add(
                            ListEntry.ProjectHeader(
                                projectId = pid,
                                name = name,
                                count = rows.size,
                                needsCount = rows.count { it.thread.needsYou },
                                folded = folded,
                            ),
                        )
                        if (!folded) {
                            for (row in rows) add(ListEntry.ThreadRow(row))
                        }
                    }
                }
            } else {
                filtered.map { ListEntry.ThreadRow(it) }
            }
            list to filtered.size
        }
        entries = computed.first
        matchedCount = computed.second
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.sidebar)
            .statusBarsPadding(),
    ) {
        // Connection / Protocol warning banner
        ConnectionBanner(state.linkState, onRetry = onRefresh)

        // Top Bar
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                modifier = Modifier
                    .weight(1f, fill = false)
                    .clip(RoundedCornerShape(8.dp))
                    .clickable(onClick = onOpenComputers)
                    .padding(horizontal = 8.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                val dotColor = when (state.linkState) {
                    is LinkState.Connected -> palette.done
                    is LinkState.Connecting, is LinkState.Reconnecting -> palette.ask
                    else -> palette.fault
                }
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .clip(CircleShape)
                        .background(dotColor),
                )
                Text(
                    text = state.activeHost?.label ?: "Battlecruiser",
                    color = palette.text,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 17.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Icon(
                    imageVector = Icons.Rounded.KeyboardArrowDown,
                    contentDescription = "Switch computer",
                    tint = palette.text3,
                    modifier = Modifier.size(18.dp),
                )
            }

            Row(verticalAlignment = Alignment.CenterVertically) {
                if (state.linksEnabled) {
                    val badgeCount = state.linksInbox + state.queuedLinksCount
                    Row(
                        modifier = Modifier
                            .clip(RoundedCornerShape(999.dp))
                            .clickable(onClick = onOpenInbox)
                            .background(if (badgeCount > 0) palette.selected else palette.panel)
                            .border(1.dp, if (badgeCount > 0) palette.primary else palette.line, RoundedCornerShape(999.dp))
                            .padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Inbox,
                            contentDescription = "Links inbox",
                            tint = if (badgeCount > 0) palette.link else palette.text2,
                            modifier = Modifier.size(16.dp),
                        )
                        Text(
                            text = if (badgeCount > 0) Formatter.count(badgeCount) else "Inbox",
                            color = if (badgeCount > 0) palette.text else palette.text2,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Medium,
                        )
                    }
                    Spacer(Modifier.width(2.dp))
                }
                val notifOn = state.preferences.backgroundService &&
                    (state.preferences.notifyAsks || state.preferences.notifyEnds)
                IconButton(onClick = onOpenNotifications) {
                    Icon(
                        imageVector = if (notifOn) Icons.Rounded.Notifications else Icons.Rounded.NotificationsOff,
                        contentDescription = if (notifOn) "Notifications on" else "Notifications off",
                        tint = if (notifOn) palette.primary else palette.text2,
                    )
                }
                IconButton(onClick = onOpenSettings) {
                    Icon(
                        imageVector = Icons.Rounded.Settings,
                        contentDescription = "Settings",
                        tint = palette.text2,
                    )
                }
            }
        }

        // Filter search input
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 4.dp)
                .clip(RoundedCornerShape(10.dp))
                .background(palette.display)
                .border(1.dp, palette.line, RoundedCornerShape(10.dp))
                .padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.Search,
                contentDescription = null,
                tint = palette.text3,
                modifier = Modifier.size(18.dp),
            )
            Box(Modifier.weight(1f)) {
                if (query.isEmpty()) {
                    Text(
                        text = "Filter threads",
                        color = palette.text3,
                        fontSize = 15.sp,
                    )
                }
                BasicTextField(
                    state = queryState,
                    lineLimits = TextFieldLineLimits.SingleLine,
                    textStyle = TextStyle(
                        fontFamily = InterFontFamily,
                        fontSize = 15.sp,
                        color = palette.text,
                    ),
                    cursorBrush = SolidColor(palette.focus),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            if (query.isNotEmpty()) {
                Icon(
                    imageVector = Icons.Rounded.Close,
                    contentDescription = "Clear filter",
                    tint = palette.text2,
                    modifier = Modifier
                        .size(20.dp)
                        .clickable { queryState.setTextAndPlaceCursorAtEnd("") },
                )
            }
        }

        // Quick Filter & Group Chips
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 12.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FilterPill(
                label = "All",
                selected = filter == ListFilter.All,
                onClick = { filter = ListFilter.All },
            )
            if (openCounts.first > 0 || filter == ListFilter.NeedsYou) {
                FilterPill(
                    label = "Needs you (${openCounts.first})",
                    selected = filter == ListFilter.NeedsYou,
                    accent = palette.ask,
                    onClick = { filter = if (filter == ListFilter.NeedsYou) ListFilter.All else ListFilter.NeedsYou },
                )
            }
            if (openCounts.second > 0 || filter == ListFilter.Active) {
                FilterPill(
                    label = "Working (${openCounts.second})",
                    selected = filter == ListFilter.Active,
                    accent = palette.working,
                    onClick = { filter = if (filter == ListFilter.Active) ListFilter.All else ListFilter.Active },
                )
            }
            FilterPill(
                label = "By project",
                selected = state.preferences.groupByProject,
                leadingIcon = {
                    Icon(
                        imageVector = Icons.Rounded.FolderOpen,
                        contentDescription = null,
                        tint = if (state.preferences.groupByProject) palette.primary else palette.text2,
                        modifier = Modifier.size(14.dp),
                    )
                },
                onClick = onToggleGroupByProject,
            )
        }

        HorizontalDivider(color = palette.line, thickness = 1.dp)

        PullToRefreshBox(
            isRefreshing = isRefreshing,
            onRefresh = {
                isRefreshing = true
                onRefresh()
            },
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth(),
        ) {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(bottom = 24.dp),
            ) {
                items(
                    items = entries,
                    key = { it.key },
                    contentType = { it.type },
                ) { entry ->
                    when (entry) {
                        is ListEntry.ProjectHeader -> {
                            ProjectGroupHeader(
                                header = entry,
                                onToggle = { foldedProjects[entry.projectId] = !entry.folded },
                            )
                        }
                        is ListEntry.ThreadRow -> {
                            ThreadListItem(
                                row = entry.model,
                                selected = state.selectedThreadId == entry.model.thread.id,
                                hideProject = state.preferences.groupByProject && query.isBlank(),
                                onClick = { onSelectThread(entry.model.thread.id) },
                            )
                            HorizontalDivider(color = palette.line, thickness = 0.5.dp)
                        }
                    }
                }

                item(key = "footer", contentType = "footer") {
                    val closedCount = openCounts.third
                    val footerText = when {
                        matchedCount == 0 && !state.isConnected -> ""
                        matchedCount == 0 && query.isNotBlank() -> "No thread matches."
                        matchedCount == 0 && filter != ListFilter.All -> "No threads in this filter."
                        matchedCount == 0 -> "There is no thread yet."
                        query.isBlank() && closedCount > 0 ->
                            "${Formatter.count(closedCount)} closed, which the filter finds"
                        else -> ""
                    }
                    if (footerText.isNotEmpty()) {
                        Text(
                            text = footerText,
                            color = palette.text3,
                            fontSize = 13.sp,
                            modifier = Modifier
                                .fillMaxWidth()
                                .navigationBarsPadding()
                                .padding(horizontal = 16.dp, vertical = 20.dp),
                        )
                    } else {
                        Spacer(Modifier.navigationBarsPadding().height(8.dp))
                    }
                }
            }
        }
    }
}

@Composable
private fun ConnectionBanner(linkState: LinkState, onRetry: () -> Unit) {
    val palette = BattlecruiserTheme.palette
    val message = when (linkState) {
        is LinkState.Connected -> return
        LinkState.Connecting -> "Connecting to computer…"
        is LinkState.Reconnecting -> "Not connected. Trying again…"
        LinkState.Disconnected -> "Disconnected. Tap to reconnect."
        LinkState.AuthLost -> "Pairing expired. Pair again."
        is LinkState.ProtocolMismatch ->
            "Protocol mismatch (app v${Protocol.PROTO}, computer v${linkState.daemonProto}). Update Battlecruiser."
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.faultGround)
            .clickable(onClick = onRetry)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        StatusMark(MarkKind.Failed, size = 14.dp)
        Text(
            text = message,
            color = palette.fault,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
        )
    }
}

@Composable
private fun FilterPill(
    label: String,
    selected: Boolean,
    accent: androidx.compose.ui.graphics.Color? = null,
    leadingIcon: (@Composable () -> Unit)? = null,
    onClick: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val bg = if (selected) palette.selected else palette.display
    val border = if (selected) (accent ?: palette.focus) else palette.line
    val fg = when {
        selected && accent != null -> accent
        selected -> palette.text
        else -> palette.text2
    }
    Row(
        modifier = Modifier
            .clip(RoundedCornerShape(18.dp))
            .background(bg)
            .border(1.dp, border, RoundedCornerShape(18.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        leadingIcon?.invoke()
        Text(
            text = label,
            color = fg,
            fontSize = 13.sp,
            fontWeight = if (selected) FontWeight.Medium else FontWeight.Normal,
            maxLines = 1,
        )
    }
}

@Composable
private fun ProjectGroupHeader(
    header: ListEntry.ProjectHeader,
    onToggle: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val tint = palette.projectTint(header.projectId)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.well)
            .clickable(onClick = onToggle)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(
            modifier = Modifier
                .size(10.dp)
                .clip(RoundedCornerShape(3.dp))
                .background(tint.ink),
        )
        Text(
            text = header.name,
            color = palette.text,
            fontWeight = FontWeight.SemiBold,
            fontSize = 13.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (header.needsCount > 0) {
            Text(
                text = "${header.needsCount} waiting",
                color = palette.ask,
                fontSize = 12.sp,
                fontWeight = FontWeight.Medium,
            )
        }
        Text(
            text = header.count.toString(),
            color = palette.text3,
            fontSize = 12.sp,
            style = TextStyle(fontFeatureSettings = "tnum"),
        )
        Icon(
            imageVector = if (header.folded) Icons.Rounded.ExpandMore else Icons.Rounded.ExpandLess,
            contentDescription = if (header.folded) "Expand project" else "Fold project",
            tint = palette.text3,
            modifier = Modifier.size(18.dp),
        )
    }
}

@Composable
private fun ThreadListItem(
    row: ThreadRowModel,
    selected: Boolean,
    hideProject: Boolean,
    onClick: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val t = row.thread
    val badge = row.badge
    val quiet = !badge.bold && badge.word.isEmpty()
    val projectTint = palette.projectTint(t.project)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(if (selected) palette.selected else palette.sidebar)
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 11.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        // Row 1: Project + Status mark + Age
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            if (!hideProject && row.projectName.isNotEmpty()) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.weight(1f, fill = false),
                ) {
                    Box(
                        modifier = Modifier
                            .size(7.dp)
                            .clip(CircleShape)
                            .background(projectTint.ink),
                    )
                    Text(
                        text = row.projectName,
                        color = palette.text2,
                        fontWeight = FontWeight.Medium,
                        fontSize = 12.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            } else {
                Spacer(Modifier.width(1.dp))
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (badge.word.isNotEmpty()) {
                    StatusMark(kind = badge.mark, size = 12.dp)
                    Text(
                        text = badge.word,
                        color = palette.colorForMark(badge.mark),
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }
                if (badge.time.isNotEmpty()) {
                    Text(
                        text = badge.time,
                        color = palette.text3,
                        fontSize = 12.sp,
                        style = TextStyle(fontFeatureSettings = "tnum"),
                    )
                }
            }
        }

        // Row 2: Thread Title
        Text(
            text = t.title.ifBlank { "Untitled thread" },
            color = if (quiet) palette.text2 else palette.text,
            fontWeight = if (badge.bold) FontWeight.SemiBold else FontWeight.Normal,
            fontSize = 15.sp,
            lineHeight = 20.sp,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )

        // Row 3: Agent icon + Account + Branch
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            val agentVec = remember(row.engine) { AgentIcons.forEngine(row.engine) }
            if (agentVec != null) {
                Icon(
                    imageVector = agentVec,
                    contentDescription = null,
                    tint = palette.agentTint(row.engine),
                    modifier = Modifier.size(13.dp),
                )
            }
            if (row.accountLabel.isNotEmpty()) {
                Text(
                    text = row.accountLabel,
                    color = palette.text3,
                    fontSize = 12.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            val branch = t.branch
            if (branch != null) {
                Row(
                    modifier = Modifier
                        .clip(RoundedCornerShape(4.dp))
                        .background(palette.well)
                        .padding(horizontal = 5.dp, vertical = 1.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.AccountTree,
                        contentDescription = null,
                        tint = palette.point,
                        modifier = Modifier.size(11.dp),
                    )
                    Text(
                        text = branch,
                        fontFamily = JetBrainsMonoFontFamily,
                        color = palette.text3,
                        fontSize = 11.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }

        // Optional latest highlight snippet
        val latestHighlight = t.highlights.firstOrNull()?.text?.takeIf { it.isNotBlank() }
        if (latestHighlight != null) {
            Text(
                text = latestHighlight,
                color = palette.text3,
                fontSize = 12.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
