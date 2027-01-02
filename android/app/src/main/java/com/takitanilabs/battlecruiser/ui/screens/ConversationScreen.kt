package com.takitanilabs.battlecruiser.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.ArrowForward
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.Layers
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.BattlecruiserController
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.nav.Neighbours
import com.takitanilabs.battlecruiser.nav.NextThread
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.ui.components.BarButton
import com.takitanilabs.battlecruiser.ui.components.ConversationStrip
import com.takitanilabs.battlecruiser.ui.components.SearchField
import com.takitanilabs.battlecruiser.ui.components.StatusMark
import com.takitanilabs.battlecruiser.ui.components.TabularNumbers
import com.takitanilabs.battlecruiser.ui.components.ThreadMeta
import com.takitanilabs.battlecruiser.ui.components.Touch
import com.takitanilabs.battlecruiser.ui.components.WaitingCount
import com.takitanilabs.battlecruiser.ui.components.current
import com.takitanilabs.battlecruiser.ui.components.entering
import com.takitanilabs.battlecruiser.ui.components.rememberMinute
import com.takitanilabs.battlecruiser.ui.components.rememberStill
import com.takitanilabs.battlecruiser.ui.components.swipes
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import kotlinx.coroutines.launch

/** The search in one conversation. The header shows it and the transcript fills in what it found. */
@Stable
class FindState {
    var open by mutableStateOf(false)
    val field = TextFieldState()
    var cursor by mutableIntStateOf(0)
    var matches by mutableStateOf<List<Int>>(emptyList())

    /** Grows with every wish to see the match at `cursor`. */
    var asked by mutableIntStateOf(0)
        private set

    fun step(by: Int) {
        if (matches.isEmpty()) return
        cursor = (cursor + by + matches.size) % matches.size
        asked++
    }

    fun first() {
        cursor = 0
        if (matches.isNotEmpty()) asked++
    }

    fun close() {
        open = false
        field.clearText()
    }
}

/**
 * One conversation with the ways to the others. The frame stays while the person goes from one to the next, and what
 * belongs to one of them (transcript, composer, search) is made new.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ConversationScreen(
    state: UiState,
    live: NavIndex,
    controller: BattlecruiserController,
    next: NextThread?,
    showBack: Boolean,
    onBack: () -> Unit,
    onSwitch: () -> Unit,
    onMenu: (Long) -> Unit,
    onPicture: (Picture) -> Unit,
    notice: @Composable () -> Unit,
) {
    val id = state.selectedThreadId ?: return
    val palette = BattlecruiserTheme.palette
    val haptics = LocalHapticFeedback.current
    val still = rememberStill(live)
    val index = still.current()
    val now = rememberMinute()
    val thread = state.threads[id]
    val host = state.activeHost?.id
    val tabs = remember(index, thread?.project) { thread?.let { index.tabs(it.project) }.orEmpty() }
    val find = remember(host, id) { FindState() }

    val room = rememberRoom()
    // A question has to be read and answered before anything else, so the rest gives way to it.
    val asking = state.transcript?.live?.asks?.isNotEmpty() == true
    val low = asking && room != Room.Enough

    BackHandler(enabled = find.open && !WindowInsets.isImeVisible) { find.close() }

    fun go(to: Long?, byStep: Boolean = false) {
        if (to == null || to == id || live.threads[to]?.isOpen != true) return
        haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
        controller.selectThread(to, byStep)
    }

    // The side that the next conversation comes in from. The first one comes with the whole screen.
    val before = remember { arrayOf<Long?>(null) }
    val from = remember(id) {
        val old = before[0]
        before[0] = id
        when {
            old == null -> 0
            else -> {
                val a = tabs.indexOfFirst { it.id == old }
                val b = tabs.indexOfFirst { it.id == id }
                if (a >= 0 && b in 0 until a) -1 else 1
            }
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.sidebar)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding(),
    ) {
        val bare = asking && room == Room.Least
        if (!bare) ConnectionBanner(state.linkState, controller::refreshNow)
        if (find.open) {
            FindBar(find)
        } else if (!bare) {
            ConversationHeader(
                thread = thread,
                index = live,
                now = now,
                from = from,
                showBack = showBack,
                onBack = onBack,
                onMenu = { onMenu(id) },
                onFind = { find.open = true },
                around = remember(tabs, id) { Neighbours(tabs, id) },
                onSwipe = { go(it) },
            )
        }
        if (state.preferences.conversationTabs && tabs.isNotEmpty() && !low) {
            ConversationStrip(
                tabs = tabs,
                index = index,
                still = still,
                selected = id,
                now = now,
                onSelect = { go(it) },
                onMenu = onMenu,
                modifier = Modifier.height(Touch),
            )
        }
        HorizontalDivider(color = palette.line, thickness = 1.dp)
        key(host, id) {
            ConversationBody(
                state = state,
                thread = thread,
                controller = controller,
                find = find,
                low = low,
                onPicture = onPicture,
                notice = notice,
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .background(palette.display)
                    .entering(id, from),
            )
        }
        if (!low) {
            ConversationBottom(
                waiting = live.counts.waiting - if (live.threads[id]?.let { it.isOpen && it.needsYou } == true) 1 else 0,
                next = next,
                title = next?.let { live.threads[it.id]?.title }.orEmpty().ifBlank { "Untitled" },
                onSwitch = onSwitch,
                onNext = { go(next?.id, byStep = true) },
            )
        }
    }
}

private enum class Room { Enough, Little, Least }

/** What the bars of Android and the keyboard leave of the height. Large letters need more of it. */
@Composable
private fun rememberRoom(): Room {
    val window = LocalWindowInfo.current
    val density = LocalDensity.current
    val bars = WindowInsets.systemBars
    val ime = WindowInsets.ime
    val room by remember(window, density, bars, ime) {
        derivedStateOf {
            val below = maxOf(bars.getBottom(density), ime.getBottom(density))
            val height = with(density) { (window.containerSize.height - bars.getTop(density) - below).toDp() }
            when {
                height < 240.dp -> Room.Least
                height < maxOf(480.dp, 360.dp * density.fontScale) -> Room.Little
                else -> Room.Enough
            }
        }
    }
    return room
}

@Composable
private fun ConversationHeader(
    thread: ThreadInfo?,
    index: NavIndex,
    now: Long,
    from: Int,
    showBack: Boolean,
    onBack: () -> Unit,
    onMenu: () -> Unit,
    onFind: () -> Unit,
    around: Neighbours,
    onSwipe: (Long) -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val scope = rememberCoroutineScope()
    val shift = remember { Animatable(0f) }
    val latest by rememberUpdatedState(Triple(around, index, thread?.id))
    val begun = remember { arrayOf(around) }
    fun near(step: Int): Long? = latest.let { (_, now, shown) -> shown?.let { begun[0].at(step, now, it) } }
    val swiped by rememberUpdatedState(onSwipe)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 56.dp)
            .swipes(
                key = Unit,
                onStart = { begun[0] = latest.first },
                onDrag = { offset ->
                    val free = near(if (offset < 0) 1 else -1) != null
                    scope.launch { shift.snapTo(offset * if (free) 0.5f else 0.1f) }
                },
                onEnd = { step ->
                    val to = if (step == 0) null else near(step)
                    scope.launch {
                        if (to != null) shift.snapTo(0f) else shift.animateTo(0f, tween(150))
                    }
                    if (to != null) swiped(to)
                },
            )
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (showBack) {
            BarButton(Icons.AutoMirrored.Rounded.ArrowBack, "Back to the threads", onBack, tint = palette.text)
        }
        val badge = remember(thread, now) { thread?.let { Formatter.badge(it, now) } }
        val title = thread?.title?.ifBlank { null } ?: "Untitled"
        val project = thread?.let { index.projectName(it.project) }
        val account = thread?.let { index.accounts[it.config.account] }.orEmpty()
        val spoken = listOfNotNull(
            title,
            badge?.word?.ifEmpty { null },
            project?.let { "project $it" },
            account.ifEmpty { null },
            thread?.branch?.let { "branch $it" },
        ).joinToString(", ")
        Row(
            modifier = Modifier
                .weight(1f)
                .clip(RoundedCornerShape(12.dp))
                .clickable(enabled = thread != null, role = Role.Button, onClick = onMenu)
                .clearAndSetSemantics {
                    contentDescription = spoken
                    role = Role.Button
                    onClick("Snooze, close or details") { onMenu(); true }
                }
                .heightIn(min = 52.dp)
                .padding(start = if (showBack) 4.dp else 12.dp, end = 4.dp)
                .graphicsLayer {
                    translationX = shift.value
                    alpha = 1f - (kotlin.math.abs(shift.value) / size.width.coerceAtLeast(1f)).coerceAtMost(0.6f)
                }
                .entering(thread?.id, from),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (badge != null && badge.mark != MarkKind.None) StatusMark(badge.mark, size = 16.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(
                        text = title,
                        color = palette.text,
                        fontWeight = FontWeight.SemiBold,
                        fontSize = 16.sp,
                        lineHeight = 20.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    Icon(
                        imageVector = Icons.Rounded.KeyboardArrowDown,
                        contentDescription = null,
                        tint = palette.text3,
                        modifier = Modifier.size(16.dp),
                    )
                }
                if (thread != null) {
                    ThreadMeta(
                        thread = thread,
                        word = if (thread.isOpen) "" else badge?.word.orEmpty(),
                        mark = badge?.mark ?: MarkKind.None,
                        projectName = project,
                        account = account,
                        engine = index.engines[thread.config.account].orEmpty(),
                    )
                }
            }
        }
        BarButton(Icons.Rounded.Search, "Find in this conversation", onFind)
    }
}

@Composable
private fun FindBar(find: FindState) {
    val palette = BattlecruiserTheme.palette
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 56.dp)
            .padding(start = 12.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        SearchField(
            state = find.field,
            hint = "Find in this conversation",
            focus = focus,
            modifier = Modifier.weight(1f),
            clears = false,
        )
        val some = find.matches.isNotEmpty()
        if (find.field.text.isNotBlank()) {
            Text(
                text = if (some) "${find.cursor + 1}/${Formatter.count(find.matches.size)}" else "0",
                color = if (some) palette.text2 else palette.fault,
                fontSize = 13.sp,
                style = TabularNumbers,
                maxLines = 1,
                modifier = Modifier
                    .padding(start = 8.dp)
                    .clearAndSetSemantics {
                        contentDescription =
                            if (some) "Match ${find.cursor + 1} of ${find.matches.size}" else "No match"
                    },
            )
        }
        BarButton(Icons.Rounded.KeyboardArrowUp, "Previous match", { find.step(-1) }, enabled = some)
        BarButton(Icons.Rounded.KeyboardArrowDown, "Next match", { find.step(1) }, enabled = some)
        BarButton(Icons.Rounded.Close, "Close find", { find.close() })
    }
}

/** At the same place as the bottom of Home, so the thumb finds the way from both. */
@Composable
private fun ConversationBottom(
    waiting: Int,
    next: NextThread?,
    title: String,
    onSwitch: () -> Unit,
    onNext: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val shape = RoundedCornerShape(12.dp)
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        // With large letters the words of the second button are worth more than the one of the first.
        val word = maxWidth / LocalDensity.current.fontScale >= 300.dp
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(palette.sidebar)
                .padding(start = 12.dp, end = 12.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier
                    .clip(shape)
                    .background(palette.raised)
                    .border(1.dp, palette.line, shape)
                    .clickable(role = Role.Button, onClick = onSwitch)
                    .clearAndSetSemantics {
                        contentDescription = when (waiting) {
                            0 -> "All threads"
                            1 -> "All threads, 1 other waits for you"
                            else -> "All threads, ${Formatter.count(waiting)} others wait for you"
                        }
                        role = Role.Button
                        onClick { onSwitch(); true }
                    }
                    .sizeIn(minWidth = Touch, minHeight = Touch)
                    .padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
            ) {
                Icon(Icons.Rounded.Layers, contentDescription = null, tint = palette.text2, modifier = Modifier.size(18.dp))
                if (word) {
                    Text("Threads", color = palette.text, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1)
                }
                WaitingCount(waiting)
            }
            val label = if (next?.attention == true) "Next needs attention" else "Next thread"
            Row(
                modifier = Modifier
                    .weight(1f)
                    .clip(shape)
                    .background(palette.raised)
                    .border(1.dp, palette.line, shape)
                    .clickable(enabled = next != null, role = Role.Button, onClick = onNext)
                    .clearAndSetSemantics {
                        contentDescription = if (next == null) "$label, there is no other" else "$label: $title"
                        role = Role.Button
                        if (next == null) disabled() else onClick { onNext(); true }
                    }
                    .heightIn(min = Touch)
                    .padding(start = 12.dp, end = 10.dp, top = 4.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                val faded = palette.text3.copy(alpha = 0.7f)
                Column(Modifier.weight(1f)) {
                    Text(
                        text = label,
                        color = when {
                            next == null -> faded
                            next.asks -> palette.ask
                            else -> palette.text2
                        },
                        fontSize = 12.sp,
                        lineHeight = 16.sp,
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = if (next == null) "There is no other" else title,
                        color = if (next == null) faded else palette.text,
                        fontSize = 13.sp,
                        lineHeight = 18.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.ArrowForward,
                    contentDescription = null,
                    tint = if (next == null) faded else palette.text2,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}
