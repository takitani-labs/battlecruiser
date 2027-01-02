package com.takitanilabs.battlecruiser.ui.screens

import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.takitanilabs.battlecruiser.BattlecruiserController
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.data.SharedLinkDraft
import com.takitanilabs.battlecruiser.net.LinkState
import com.takitanilabs.battlecruiser.net.PairOutcome
import com.takitanilabs.battlecruiser.service.ThreadAddress
import com.takitanilabs.battlecruiser.ui.components.FullScreenPictureDialog
import com.takitanilabs.battlecruiser.ui.components.entering
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import kotlinx.coroutines.CancellationException

private enum class Place { Home, Conversation, Links }

/** From this width on, Home stays beside the conversation. */
private val TwoPanes = 840.dp
private val HomePane = 360.dp

@Composable
fun BattlecruiserRoot(
    state: UiState,
    controller: BattlecruiserController,
    over: Overlays,
) {
    val haptics = LocalHapticFeedback.current
    LaunchedEffect(controller) {
        controller.actions.done.collect { haptics.performHapticFeedback(HapticFeedbackType.Confirm) }
    }
    val doing by controller.actions.state.collectAsStateWithLifecycle()
    val covered = over.cover || doing.question != null
    // Again with every return, because a link from another app opens a second activity, which has sheets of its own.
    LifecycleResumeEffect(covered) {
        controller.setCovered(covered)
        onPauseOrDispose {}
    }
    val authLost = state.linkState is LinkState.AuthLost
    val forcePair = state.activeHost == null || authLost
    if (forcePair || over.pairing != null) {
        fun leave() = over.pair(null)
        if (!forcePair) BackHandler { leave() }
        PairScreen(
            initialAddress = over.pairing?.ifEmpty { null } ?: state.activeHost?.baseUrl?.takeIf { authLost }.orEmpty(),
            authExpired = authLost && over.pairing.isNullOrEmpty(),
            canDismiss = !forcePair,
            existingHosts = state.hosts,
            request = over.pairRequest,
            onDismiss = { leave() },
            onSelectExisting = { id ->
                controller.selectHost(id)
                leave()
            },
            onPair = { address, code ->
                controller.pairHost(address, code).also { if (it is PairOutcome.Success) leave() }
            },
        )
        return
    }

    val palette = BattlecruiserTheme.palette
    val context = LocalContext.current.applicationContext
    val navigator = controller.navigator
    val index by navigator.index.collectAsStateWithLifecycle()
    val home by navigator.home.collectAsStateWithLifecycle()
    val searches by navigator.searches.collectAsStateWithLifecycle()
    val reveal by navigator.reveal.collectAsStateWithLifecycle()

    val top = HomeTop(
        computer = state.activeHost?.label ?: "Battlecruiser",
        link = state.linkState,
        links = if (state.linksEnabled) state.linksInbox + state.queuedLinks.size else null,
        notifications = state.preferences.backgroundService &&
            (state.preferences.notifyAsks || state.preferences.notifyEnds),
        unsaved = state.refusedLinks,
    )
    val showUnsaved = { over.sheet = RootSheet.UnsavedLinks }
    val homeActions = remember(controller, over) {
        HomeActions(
            onComputers = { over.sheet = RootSheet.Computers },
            onLinks = controller::openLinks,
            onUnsaved = showUnsaved,
            onNotifications = { over.sheet = RootSheet.Notifications },
            onSettings = { over.sheet = RootSheet.Settings },
            onProjects = { over.sheet = RootSheet.Projects },
            onRefresh = controller::refreshNow,
            onOpen = { id ->
                if (controller.uiState.value.threads[id] != null) {
                    haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                    controller.selectThread(id)
                }
            },
            onMenu = { id -> over.menu = controller.uiState.value.activeHost?.let { ThreadAddress(it.id, id) } },
        )
    }
    val notice: @Composable () -> Unit = {
        NoticeBar(doing.notice, state.isConnected, controller.actions::undo, showUnsaved, controller.actions::dismiss)
    }
    // The switcher covers the pages, so it shows the notice then.
    val below = if (over.sheet == RootSheet.Switcher) ({}) else notice
    val place = when {
        state.linksOpen && state.linksEnabled -> Place.Links
        state.selectedThreadId != null -> Place.Conversation
        else -> Place.Home
    }

    @Composable
    fun homePane(notice: @Composable () -> Unit) = HomeScreen(
        top = top,
        live = index,
        home = home,
        reveal = reveal,
        current = state.selectedThreadId,
        navigator = navigator,
        actions = homeActions,
        notice = notice,
    )

    @Composable
    fun rightPane(showBack: Boolean, notice: @Composable () -> Unit) {
        when (place) {
            Place.Links -> Box {
                LinksScreen(
                    state = state,
                    showBackButton = showBack,
                    onBack = controller::closeLinks,
                    onRefresh = controller::loadLinks,
                    onAddLink = { over.share(SharedLinkDraft()) },
                    onArchiveLink = controller::archiveLink,
                    onUnsaved = showUnsaved,
                )
                Box(Modifier.align(Alignment.BottomCenter).navigationBarsPadding()) { notice() }
            }
            Place.Conversation -> ConversationScreen(
                state = state,
                live = index,
                controller = controller,
                next = remember(index, state.selectedThreadId, home, searches, state.preferences.conversationTabs) {
                    controller.nextThread()
                },
                showBack = showBack,
                onBack = { controller.selectThread(null) },
                onSwitch = { over.sheet = RootSheet.Switcher },
                onMenu = homeActions.onMenu,
                onPicture = { over.picture = it },
                notice = notice,
            )
            Place.Home -> NothingOpen()
        }
    }

    fun up() {
        if (place == Place.Links) controller.closeLinks() else controller.selectThread(null)
    }

    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.sidebar),
    ) {
        if (maxWidth >= TwoPanes) {
            Row(Modifier.fillMaxSize()) {
                Box(Modifier.width(HomePane).fillMaxHeight()) { homePane(below) }
                VerticalDivider(color = palette.line, thickness = 1.dp)
                Box(Modifier.weight(1f).fillMaxHeight().background(palette.display)) {
                    BackHandler(enabled = place != Place.Home) { up() }
                    rightPane(showBack = false, notice = {})
                }
            }
        } else {
            var back by remember { mutableFloatStateOf(0f) }
            val before = remember { arrayOf(place) }
            val from = remember(place) {
                val old = before[0]
                before[0] = place
                if (old == place) 0 else if (place == Place.Home) -1 else 1
            }
            key(place) {
                // The newest handler is asked first, so those of the page itself come after this one.
                PredictiveBackHandler(enabled = place != Place.Home) { events ->
                    try {
                        events.collect { back = it.progress }
                        up()
                    } catch (_: CancellationException) {
                        // Let go: everything stays as it was.
                    } finally {
                        back = 0f
                    }
                }
                Box(
                    Modifier
                        .fillMaxSize()
                        .entering(place, from)
                        .graphicsLayer {
                            translationX = back * 64.dp.toPx()
                            alpha = 1f - 0.4f * back
                        },
                ) {
                    if (place == Place.Home) homePane(below) else rightPane(showBack = true, notice = below)
                }
            }
        }
    }

    over.link?.let { draft ->
        key(draft, over.linkSession) {
            ShareLinkSheet(
                draft = draft,
                index = index,
                connected = state.isConnected,
                request = over.linkRequest,
                onSave = controller::saveLink,
                onDismiss = { over.share(null) },
                onSaved = { queuedOffline ->
                    val text = if (queuedOffline) "Queued offline for Inbox" else "Saved to Inbox"
                    Toast.makeText(context, text, Toast.LENGTH_SHORT).show()
                    over.share(null)
                },
            )
        }
    }

    key(over.session) {
        val close = { over.sheet = null }
        when (over.sheet) {
            RootSheet.Settings -> SettingsSheet(state, controller::updatePreferences, close)
            RootSheet.Notifications -> NotificationsSheet(state, controller::updatePreferences, close)
            RootSheet.Computers -> ComputersSheet(
                state = state,
                onSelectHost = controller::selectHost,
                onPairNew = {
                    close()
                    over.pair("")
                },
                onRemoveHost = controller::removeHost,
                onDismiss = close,
            )
            RootSheet.Projects -> ProjectPicker(
                live = index,
                selected = home.project,
                none = "All projects",
                counts = true,
                onSelect = navigator::selectProject,
                onDismiss = close,
            )
            RootSheet.Switcher -> Switcher(
                live = index,
                current = state.selectedThreadId,
                navigator = navigator,
                onOpen = homeActions.onOpen,
                onMenu = homeActions.onMenu,
                onDismiss = close,
                notice = notice,
            )
            RootSheet.UnsavedLinks -> UnsavedLinksSheet(
                links = state.refusedLinks,
                projectName = { state.projects[it]?.name },
                request = over.retryRequest,
                onRetry = controller::retryLinks,
                onDiscard = controller::discardLink,
                onDismiss = {
                    over.retryRequest.drop()
                    close()
                },
            )
            null -> {}
        }

        over.menu?.let { at ->
            val thread = state.threads[at.threadId].takeIf { at.hostId == state.activeHost?.id }
            if (thread == null) {
                over.menu = null
            } else {
                key(at) {
                    ThreadMenu(
                        thread = thread,
                        index = index,
                        connected = state.isConnected,
                        busy = thread.id in doing.busy,
                        onSnooze = { controller.actions.snooze(thread.id) },
                        onUnsnooze = { controller.actions.unsnooze(thread.id) },
                        onClose = { controller.actions.close(thread.id) },
                        onDismiss = { over.menu = null },
                    )
                }
            }
        }
    }
    over.picture?.let { picture ->
        FullScreenPictureDialog(
            picture = picture,
            peekCached = controller.pictureCache::peek,
            loadBitmap = controller::loadPicture,
            onDismiss = { over.picture = null },
        )
    }
    doing.question?.let { question ->
        key(question) { CloseDialog(question, controller.actions::closeAnyway, controller.actions::keepOpen) }
    }
}

@Composable
private fun NothingOpen() {
    val palette = BattlecruiserTheme.palette
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text("No thread open", color = palette.text2, fontSize = 16.sp)
            Text("Choose one on the left.", color = palette.text3, fontSize = 14.sp)
        }
    }
}
