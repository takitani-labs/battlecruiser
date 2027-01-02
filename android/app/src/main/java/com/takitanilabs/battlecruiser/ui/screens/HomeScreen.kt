package com.takitanilabs.battlecruiser.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.Inbox
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsOff
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.data.QueuedLink
import com.takitanilabs.battlecruiser.data.notSaved
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.nav.Anchor
import com.takitanilabs.battlecruiser.nav.Found
import com.takitanilabs.battlecruiser.nav.Home
import com.takitanilabs.battlecruiser.nav.HomeState
import com.takitanilabs.battlecruiser.nav.ListPosition
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.nav.Navigator
import com.takitanilabs.battlecruiser.nav.RowList
import com.takitanilabs.battlecruiser.nav.Standing
import com.takitanilabs.battlecruiser.nav.Still
import com.takitanilabs.battlecruiser.nav.StripPlace
import com.takitanilabs.battlecruiser.nav.neighbourPlace
import com.takitanilabs.battlecruiser.net.LinkState
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.ui.components.Badge
import com.takitanilabs.battlecruiser.ui.components.BarButton
import com.takitanilabs.battlecruiser.ui.components.ProjectStrip
import com.takitanilabs.battlecruiser.ui.components.RowActions
import com.takitanilabs.battlecruiser.ui.components.SearchField
import com.takitanilabs.battlecruiser.ui.components.StatusMark
import com.takitanilabs.battlecruiser.ui.components.ThreadList
import com.takitanilabs.battlecruiser.ui.components.Touch
import com.takitanilabs.battlecruiser.ui.components.current
import com.takitanilabs.battlecruiser.ui.components.entering
import com.takitanilabs.battlecruiser.ui.components.holding
import com.takitanilabs.battlecruiser.ui.components.rememberMinute
import com.takitanilabs.battlecruiser.ui.components.rememberStill
import com.takitanilabs.battlecruiser.ui.components.swipes
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import kotlin.math.ceil
import kotlin.math.floor
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** What the top of Home says about the computer. Nothing in here changes while an agent writes. */
@Immutable
data class HomeTop(
    val computer: String,
    val link: LinkState,
    /** Null while the computer has them turned off. */
    val links: Long?,
    val notifications: Boolean,
    val unsaved: List<QueuedLink>,
)

@Immutable
data class HomeActions(
    val onComputers: () -> Unit,
    val onLinks: () -> Unit,
    val onUnsaved: () -> Unit,
    val onNotifications: () -> Unit,
    val onSettings: () -> Unit,
    val onProjects: () -> Unit,
    val onRefresh: () -> Unit,
    val onOpen: (Long) -> Unit,
    val onMenu: (Long) -> Unit,
)

@Composable
fun HomeScreen(
    top: HomeTop,
    live: NavIndex,
    home: Home,
    reveal: Long?,
    current: Long?,
    navigator: Navigator,
    actions: HomeActions,
    notice: @Composable () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val still = rememberStill(live)
    val index = still.current()
    val now = rememberMinute()
    val pager = rememberProjectPager(index, live, home.project, navigator)
    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.sidebar)
            .statusBarsPadding(),
    ) {
        ConnectionBanner(top.link, actions.onRefresh)
        UnsavedLinksBanner(top.unsaved, actions.onUnsaved)
        HomeHeader(top, actions)
        val left = remember(home.host) { navigator.stripPlace() }
        val strip = remember(home.host) { LazyListState(left.position.index, left.position.offset) }
        val shown by rememberUpdatedState(index.strip to home.project)
        DisposableEffect(strip) {
            onDispose {
                val position = ListPosition(strip.firstVisibleItemIndex, strip.firstVisibleItemScrollOffset)
                navigator.keepStripPlace(home.host, StripPlace(position, shown))
            }
        }
        ProjectStrip(
            index = index,
            still = still,
            selected = home.project,
            state = strip,
            shown = left.shown,
            onSelect = pager::jump,
            modifier = Modifier.height(Touch),
        )
        HorizontalDivider(color = palette.line, thickness = 1.dp)
        Box(Modifier.weight(1f)) {
            Pages(pager, index, live, still, home, reveal, current, now, navigator, top.link, actions)
            Box(Modifier.align(Alignment.BottomCenter)) { notice() }
        }
        HorizontalDivider(color = palette.line, thickness = 1.dp)
        HomeBottom(index, home, current, navigator, actions)
    }
}

/** Which projects are on screen, and how far the finger has moved them. Positions count in pages. */
private class ProjectPager(
    private val scope: CoroutineScope,
    private val navigator: Navigator,
    private val haptic: () -> Unit,
) {
    var order: List<Long?> = listOf(null)
    var live: NavIndex? = null
    var project: Long? = null
    var width = 1f
    private var settling: Job? = null
    private var asked: Long? = null

    /** The pages keep their order until the one that was swiped to has arrived. */
    var busy by mutableStateOf(false)
        private set

    var moved by mutableStateOf<Float?>(null)
        private set

    /** The project that was chosen with a tap, and the side its list comes in from. */
    var arrival by mutableStateOf<Pair<Long?, Int>?>(null)
        private set

    fun place(): Int = order.indexOf(project).coerceAtLeast(0)

    /** `next` is on Home now, whoever chose it. */
    fun show(next: Long?) {
        if (next == project) return
        if (next != asked) arrival = next to side(next)
        project = next
        asked = next
    }

    fun settled() {
        arrival = null
    }

    private fun side(to: Long?): Int {
        val at = order.indexOf(to)
        return if (at < 0 || at > order.indexOf(project)) 1 else -1
    }

    fun jump(to: Long?) {
        if (to == project) return
        if (to != null && live?.knows(to) != true) return
        settling?.cancel()
        moved = null
        busy = false
        haptic()
        navigator.selectProject(to)
    }

    fun drag(offset: Float) {
        settling?.cancel()
        arrival = null
        busy = true
        val at = place()
        val step = if (offset < 0) 1 else -1
        val free = neighbourPlace(order, project, step) != null
        moved = at - offset / width * if (free) 1f else 0.15f
    }

    fun release(step: Int) {
        val from = moved ?: return
        val at = place()
        val to = neighbourPlace(order, project, step)?.takeIf { order[it] == null || live?.knows(order[it]!!) == true }
        if (to != null) {
            haptic()
            asked = order[to]
            navigator.selectProject(asked)
        }
        settling = scope.launch {
            animate(from, (to ?: at).toFloat(), animationSpec = tween(180, easing = FastOutSlowInEasing)) { value, _ ->
                moved = value
            }
            moved = null
            busy = false
        }
    }
}

@Composable
private fun rememberProjectPager(index: NavIndex, live: NavIndex, project: Long?, navigator: Navigator): ProjectPager {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val pager = remember(index.host) {
        ProjectPager(scope, navigator) { haptics.performHapticFeedback(HapticFeedbackType.SegmentTick) }
            .also { it.show(project) }
            .also { it.settled() }
    }
    val order = remember(index.strip, project) {
        buildList {
            add(null)
            addAll(index.strip)
            if (project != null && project !in index.strip) add(project)
        }
    }
    pager.show(project)
    if (!pager.busy) pager.order = order
    pager.live = live
    return pager
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Pages(
    pager: ProjectPager,
    index: NavIndex,
    live: NavIndex,
    still: Still<NavIndex>,
    home: Home,
    reveal: Long?,
    current: Long?,
    now: Long,
    navigator: Navigator,
    link: LinkState,
    actions: HomeActions,
) {
    var refreshing by remember { mutableStateOf(false) }
    LaunchedEffect(refreshing) {
        if (!refreshing) return@LaunchedEffect
        delay(600L)
        refreshing = false
    }
    val order = pager.order
    val places by remember(order, home.project) {
        derivedStateOf {
            val moved = pager.moved
            if (moved == null) {
                listOf(pager.place())
            } else {
                listOf(floor(moved).toInt(), ceil(moved).toInt()).distinct().filter { it in order.indices }
            }
        }
    }
    PullToRefreshBox(
        isRefreshing = refreshing,
        onRefresh = {
            refreshing = true
            actions.onRefresh()
        },
        modifier = Modifier
            .fillMaxSize()
            .clipToBounds()
            .holding(still)
            .swipes(pager, onDrag = { pager.drag(it) }, onEnd = { pager.release(it) }),
    ) {
        for (place in places) {
            val project = order[place]
            key(index.host, project) {
                val from = pager.arrival?.takeIf { it.first == project }?.second ?: 0
                Box(
                    Modifier
                        .fillMaxSize()
                        .graphicsLayer {
                            pager.width = size.width.coerceAtLeast(1f)
                            translationX = (place - (pager.moved ?: place.toFloat())) * size.width
                        }
                        .entering(pager.arrival, from),
                ) {
                    val own = project == home.project
                    HomePage(
                        project = project,
                        state = if (own) home.state else navigator.homeState(project),
                        index = index,
                        live = live,
                        still = still,
                        reveal = reveal.takeIf { own },
                        current = current,
                        now = now,
                        navigator = navigator,
                        link = link,
                        actions = actions,
                    )
                }
            }
        }
    }
}

@Composable
private fun HomePage(
    project: Long?,
    state: HomeState,
    index: NavIndex,
    live: NavIndex,
    still: Still<NavIndex>,
    reveal: Long?,
    current: Long?,
    now: Long,
    navigator: Navigator,
    link: LinkState,
    actions: HomeActions,
) {
    val query = state.query
    val haptics = LocalHapticFeedback.current
    var found by remember { mutableStateOf(navigator.found(project)?.takeIf { it.query == query }) }
    LaunchedEffect(index, query) {
        val next = if (query.isBlank()) null else navigator.find(index, project, query)
        navigator.keepFound(index.host, project, next)
        found = next
    }
    // Results stay until those of the next letter are there. The list comes back at once.
    val results = found.takeIf { query.isNotBlank() }
    val rows = remember(index, results, state.snoozedOpen, state.closedOpen) {
        if (results != null) {
            RowList.of(results.rows)
        } else {
            RowList.of(index.listing(project), state.snoozedOpen, state.closedOpen)
        }
    }
    val rowActions = remember(actions, navigator) {
        RowActions(
            onOpen = actions.onOpen,
            onMenu = actions.onMenu,
            onDisclose = { standing ->
                navigator.changeHome {
                    when (standing) {
                        Standing.Snoozed -> it.copy(snoozedOpen = !it.snoozedOpen)
                        else -> it.copy(closedOpen = !it.closedOpen)
                    }
                }
            },
        )
    }
    Column(Modifier.fillMaxSize()) {
        if (results != null) MatchCount(results, index, project)
        key(results?.query, index.ready) {
            val list = remember {
                val at = navigator.anchor(project, results?.query.orEmpty())?.find(rows) ?: ListPosition.Top
                LazyListState(at.index, at.offset)
            }
            val latest by rememberUpdatedState(rows)
            DisposableEffect(list) {
                val host = index.host
                onDispose {
                    if (!index.ready) return@onDispose
                    val place = ListPosition(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset)
                    navigator.keepAnchor(host, project, Anchor(latest, place), results?.query.orEmpty())
                }
            }
            val above = with(LocalDensity.current) { 96.dp.roundToPx() }
            LaunchedEffect(reveal, index, rows) {
                if (reveal == null || query.isNotBlank()) return@LaunchedEffect
                navigator.takeReveal(index, rows)?.let { list.requestScrollToItem(it, -above) }
            }
            ThreadList(
                rows = rows,
                index = index,
                live = live,
                still = still,
                project = project,
                current = current,
                now = now,
                state = list,
                actions = rowActions,
                modifier = Modifier.fillMaxSize(),
            ) { alone ->
                EmptyHome(alone, results, index, project, link, actions) {
                    haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                    navigator.searchAll()
                }
            }
        }
    }
}

@Composable
private fun MatchCount(found: Found, index: NavIndex, project: Long?) {
    val scope = if (project == null) "all projects" else index.projectName(project)
    val many = if (found.count == 1) "1 match" else "${Formatter.count(found.count)} matches"
    Text(
        text = "$many in $scope",
        color = BattlecruiserTheme.palette.text2,
        fontSize = 13.sp,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 8.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
    )
}

@Composable
private fun LazyItemScope.EmptyHome(
    alone: Boolean,
    found: Found?,
    index: NavIndex,
    project: Long?,
    link: LinkState,
    actions: HomeActions,
    onSearchAll: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val name = project?.let(index::projectName)
    var offer: Pair<String, () -> Unit>? = null
    val title: String
    val more: String
    when {
        found != null -> {
            title = "Nothing matches \"${found.query.trim()}\""
            more = if (name == null) "Looked in every thread, also the closed ones." else "Looked in every thread of $name."
            if (name != null) offer = "Search all projects" to onSearchAll
        }
        !index.ready && link is LinkState.AuthLost -> {
            title = "This phone has to be paired again"
            more = "The computer no longer accepts it."
        }
        !index.ready && (link is LinkState.Connecting || link is LinkState.Connected) -> {
            title = "Loading threads"
            more = "Waiting for the computer."
        }
        !index.ready -> {
            title = "Not connected"
            more = "The threads come as soon as the computer answers."
            offer = "Try again" to actions.onRefresh
        }
        name != null -> {
            title = if (alone) "No threads in $name" else "No open threads in $name"
            more = if (alone) "Start one on the computer." else "The ones below are still there."
            offer = "Other projects" to actions.onProjects
        }
        else -> {
            title = if (alone) "No threads yet" else "No open threads"
            more = if (alone) "Start one on the computer." else "The ones below are still there."
        }
    }
    Column(
        modifier = (if (alone) Modifier.fillParentMaxSize() else Modifier.fillMaxWidth())
            .padding(horizontal = 32.dp, vertical = 40.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(
            text = title,
            color = palette.text,
            fontSize = 16.sp,
            lineHeight = 22.sp,
            fontWeight = FontWeight.SemiBold,
            textAlign = TextAlign.Center,
        )
        Text(more, color = palette.text2, fontSize = 14.sp, lineHeight = 20.sp, textAlign = TextAlign.Center)
        offer?.let { (label, act) ->
            OutlinedButton(
                onClick = act,
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier.padding(top = 8.dp).heightIn(min = Touch),
            ) {
                Text(label, color = palette.text)
            }
        }
    }
}

@Composable
private fun HomeHeader(top: HomeTop, actions: HomeActions) {
    val palette = BattlecruiserTheme.palette
    val connected = top.link is LinkState.Connected
    val state = when (top.link) {
        is LinkState.Connected -> "connected"
        LinkState.Connecting, is LinkState.Reconnecting -> "connecting"
        else -> "not connected"
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(52.dp)
            .padding(start = 4.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.weight(1f)) {
            Row(
                modifier = Modifier
                    .clip(RoundedCornerShape(12.dp))
                    .clickable(role = Role.Button, onClick = actions.onComputers)
                    .clearAndSetSemantics {
                        contentDescription = "Computer ${top.computer}, $state"
                        role = Role.Button
                        onClick("Choose a computer") { actions.onComputers(); true }
                    }
                    .heightIn(min = Touch)
                    .padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                val dot = when (top.link) {
                    is LinkState.Connected -> palette.done
                    LinkState.Connecting, is LinkState.Reconnecting -> palette.ask
                    else -> palette.fault
                }
                Box(
                    Modifier
                        .size(9.dp)
                        .clip(CircleShape)
                        .then(if (connected) Modifier.background(dot) else Modifier.border(2.dp, dot, CircleShape)),
                )
                Text(
                    text = top.computer,
                    color = palette.text,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 17.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                Icon(
                    imageVector = Icons.Rounded.KeyboardArrowDown,
                    contentDescription = null,
                    tint = palette.text3,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
        if (top.links != null) {
            Box {
                val many = top.links
                BarButton(
                    icon = Icons.Rounded.Inbox,
                    label = if (many > 0) "Links inbox, ${Formatter.counted(many, "link")}" else "Links inbox",
                    onClick = actions.onLinks,
                )
                if (many > 0) {
                    Badge(
                        text = if (many > 99) "99+" else many.toString(),
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .padding(top = 5.dp, end = 3.dp)
                            .clearAndSetSemantics {},
                    )
                }
            }
        }
        BarButton(
            icon = if (top.notifications) Icons.Rounded.Notifications else Icons.Rounded.NotificationsOff,
            label = if (top.notifications) "Notifications, on" else "Notifications, off",
            onClick = actions.onNotifications,
        )
        BarButton(Icons.Rounded.Settings, "Settings", onClick = actions.onSettings)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HomeBottom(
    index: NavIndex,
    home: Home,
    current: Long?,
    navigator: Navigator,
    actions: HomeActions,
) {
    val palette = BattlecruiserTheme.palette
    val focus = LocalFocusManager.current
    val field = remember(home.host, home.project) { TextFieldState(home.state.query) }
    val asked = remember { FocusRequester() }
    var focused by remember { mutableStateOf(false) }

    LaunchedEffect(field) {
        snapshotFlow { field.text.toString() }.collect { typed ->
            if (navigator.home.value.let { it.host == home.host && it.project == home.project }) {
                navigator.changeHome { it.copy(query = typed) }
            }
        }
    }
    LaunchedEffect(field, home.state.query) {
        // Something else than the field cleared it, such as a notification.
        if (navigator.home.value.state.query.isEmpty() && home.state.query.isEmpty() && field.text.isNotEmpty()) {
            field.setTextAndPlaceCursorAtEnd("")
        }
    }
    val keyboard = WindowInsets.isImeVisible
    LaunchedEffect(keyboard) {
        if (!keyboard && focused && field.text.isEmpty()) focus.clearFocus()
    }
    // The keyboard goes first. It would not by itself, since this is asked before it.
    BackHandler(enabled = home.state.query.isNotEmpty() && !keyboard) {
        field.clearText()
        focus.clearFocus()
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.sidebar)
            .navigationBarsPadding()
            .imePadding(),
    ) {
        val last = remember(index, home.project, current) { navigator.lastThread(index, home.project) }
        val thread = last?.takeIf { it != current && !focused }?.let { index.threads[it] }
        if (thread != null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = Touch)
                    .clickable(onClickLabel = "Resume", role = Role.Button) { actions.onOpen(thread.id) }
                    .padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Icon(Icons.Rounded.History, contentDescription = null, tint = palette.link, modifier = Modifier.size(18.dp))
                Text("Resume", color = palette.link, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                Text(
                    text = thread.title.ifBlank { "Untitled" },
                    color = palette.text2,
                    fontSize = 14.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
            }
            HorizontalDivider(color = palette.line, thickness = 1.dp)
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            ProjectsButton(actions.onProjects)
            SearchField(
                state = field,
                hint = if (home.project == null) "Search all threads" else "Search ${index.projectName(home.project)}",
                focus = asked,
                onFocus = { focused = it },
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun ProjectsButton(onClick: () -> Unit) {
    val palette = BattlecruiserTheme.palette
    val shape = RoundedCornerShape(12.dp)
    Row(
        modifier = Modifier
            .clip(shape)
            .background(palette.raised)
            .border(1.dp, palette.line, shape)
            .clickable(role = Role.Button, onClick = onClick)
            .heightIn(min = Touch)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(Icons.Rounded.FolderOpen, contentDescription = null, tint = palette.text2, modifier = Modifier.size(18.dp))
        Text("Projects", color = palette.text, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1)
    }
}

@Composable
fun ConnectionBanner(linkState: LinkState, onRetry: () -> Unit) {
    val message = when (linkState) {
        is LinkState.Connected -> null
        LinkState.Connecting -> "Connecting to computer…"
        is LinkState.Reconnecting -> "Not connected. Trying again…"
        LinkState.Disconnected -> "Disconnected. Tap to reconnect."
        LinkState.AuthLost -> "Pairing expired. Pair again."
        is LinkState.ProtocolMismatch ->
            "Protocol mismatch (app v${Protocol.PROTO}, computer v${linkState.daemonProto}). Update Battlecruiser."
    }
    // It moves everything below it, so a link that is back in a moment does without.
    val passing = linkState is LinkState.Connecting || linkState is LinkState.Reconnecting
    var late by remember { mutableStateOf(false) }
    LaunchedEffect(passing) {
        late = false
        if (passing) {
            delay(1_500)
            late = true
        }
    }
    if (message == null || passing && !late) return
    Banner(message, "Connect now", onRetry)
}

/** Stays while the computer refuses any, because the inbox cannot be reached while Links is off. */
@Composable
fun UnsavedLinksBanner(links: List<QueuedLink>, onShow: () -> Unit) {
    if (links.isNotEmpty()) Banner(notSaved(links), "Show", onShow)
}

@Composable
private fun Banner(message: String, label: String, onClick: () -> Unit) {
    val palette = BattlecruiserTheme.palette
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.faultGround)
            .clickable(onClickLabel = label, onClick = onClick)
            .heightIn(min = Touch)
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        StatusMark(MarkKind.Failed, size = 16.dp)
        Text(
            text = message,
            color = palette.fault,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
            modifier = Modifier.padding(vertical = 8.dp),
        )
    }
}
