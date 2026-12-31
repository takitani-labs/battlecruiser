package com.takitanilabs.battlecruiser

import android.content.Intent
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.takitanilabs.battlecruiser.data.SharedLinkDraft
import com.takitanilabs.battlecruiser.data.SharedLinkParser
import com.takitanilabs.battlecruiser.net.LinkState
import com.takitanilabs.battlecruiser.service.NotificationHelper
import com.takitanilabs.battlecruiser.ui.screens.ComputersSheet
import com.takitanilabs.battlecruiser.ui.screens.LinksScreen
import com.takitanilabs.battlecruiser.ui.screens.NotificationsSheet
import com.takitanilabs.battlecruiser.ui.screens.PairScreen
import com.takitanilabs.battlecruiser.ui.screens.SettingsSheet
import com.takitanilabs.battlecruiser.ui.screens.ShareLinkSheet
import com.takitanilabs.battlecruiser.ui.screens.ThreadListScreen
import com.takitanilabs.battlecruiser.ui.screens.ThreadScreen
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.paletteFor

class MainActivity : ComponentActivity() {
    private val controller: BattlecruiserController
        get() = (application as BattlecruiserApp).controller

    private var pendingPairLink by mutableStateOf<String?>(null)
    private var pendingSharedLink by mutableStateOf<SharedLinkDraft?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        handleIntent(intent)

        setContent {
            val state by controller.uiState.collectAsStateWithLifecycle()
            val systemDark = isSystemInDarkTheme()
            val palette = remember(state.preferences.theme, systemDark) {
                paletteFor(state.preferences.theme, systemDark)
            }

            SideEffect {
                val style = if (palette.isDark) {
                    SystemBarStyle.dark(Color.Transparent.toArgb())
                } else {
                    SystemBarStyle.light(Color.Transparent.toArgb(), Color.Transparent.toArgb())
                }
                enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
            }

            val lifecycleOwner = LocalLifecycleOwner.current
            DisposableEffect(lifecycleOwner) {
                val observer = LifecycleEventObserver { _, event ->
                    when (event) {
                        Lifecycle.Event.ON_RESUME -> controller.setForeground(true)
                        Lifecycle.Event.ON_PAUSE -> controller.setForeground(false)
                        else -> {}
                    }
                }
                lifecycleOwner.lifecycle.addObserver(observer)
                onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
            }

            BattlecruiserTheme(
                scheme = state.preferences.theme,
                proseSp = state.preferences.proseSp,
            ) {
                BattlecruiserRoot(
                    state = state,
                    controller = controller,
                    initialPairLink = pendingPairLink,
                    onConsumePairLink = { pendingPairLink = null },
                    pendingSharedLink = pendingSharedLink,
                    onConsumeSharedLink = { pendingSharedLink = null },
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIntent(intent)
    }

    private fun handleIntent(intent: Intent?) {
        if (intent == null) return
        if (intent.action == Intent.ACTION_SEND && intent.type?.startsWith("text/") == true) {
            val text = intent.getStringExtra(Intent.EXTRA_TEXT)
            val subject = intent.getStringExtra(Intent.EXTRA_SUBJECT)
            val draft = SharedLinkParser.parse(rawUrl = null, rawText = text, rawSubject = subject)
            if (draft.url.isNotBlank() || draft.note.isNotBlank()) {
                pendingSharedLink = draft
            }
            // Clear action so activity recreation does not re-open the share sheet.
            intent.action = null
            return
        }
        val threadId = intent.getLongExtra(NotificationHelper.EXTRA_THREAD_ID, 0L)
        if (threadId > 0L) {
            controller.selectThread(threadId)
            return
        }
        val uri = intent.dataString
        if (!uri.isNullOrBlank() && uri.startsWith("battlecruiser://", ignoreCase = true)) {
            pendingPairLink = uri
        }
    }
}

@Composable
private fun BattlecruiserRoot(
    state: UiState,
    controller: BattlecruiserController,
    initialPairLink: String?,
    onConsumePairLink: () -> Unit,
    pendingSharedLink: SharedLinkDraft?,
    onConsumeSharedLink: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val context = LocalContext.current
    var showPairModal by remember { mutableStateOf(false) }
    var showSettings by remember { mutableStateOf(false) }
    var showNotifications by remember { mutableStateOf(false) }
    var showComputers by remember { mutableStateOf(false) }
    var showLinksInbox by remember { mutableStateOf(false) }
    var manualShareDraft by remember { mutableStateOf<SharedLinkDraft?>(null) }

    LaunchedEffect(state.linksEnabled) {
        if (!state.linksEnabled && showLinksInbox) {
            showLinksInbox = false
        }
    }

    val forcePair = state.activeHost == null || state.linkState is LinkState.AuthLost
    val showPair = forcePair || showPairModal || initialPairLink != null

    if (showPair) {
        val prefillHost = initialPairLink ?: if (state.linkState is LinkState.AuthLost) {
            state.activeHost?.baseUrl.orEmpty()
        } else {
            ""
        }
        val authExpiredBanner = state.linkState is LinkState.AuthLost && initialPairLink == null
        if (!forcePair) {
            BackHandler {
                showPairModal = false
                onConsumePairLink()
            }
        }
        PairScreen(
            initialAddress = prefillHost,
            authExpired = authExpiredBanner,
            canDismiss = !forcePair,
            existingHosts = state.hosts,
            onDismiss = {
                showPairModal = false
                onConsumePairLink()
            },
            onSelectExisting = { id ->
                controller.selectHost(id)
                showPairModal = false
                onConsumePairLink()
            },
            onPair = { addr, code ->
                val res = controller.pairHost(addr, code)
                if (res is com.takitanilabs.battlecruiser.net.PairOutcome.Success) {
                    showPairModal = false
                    onConsumePairLink()
                }
                res
            },
        )
        return
    }

    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.sidebar),
    ) {
        val isTwoPane = maxWidth >= 840.dp
        if (isTwoPane) {
            Row(Modifier.fillMaxSize()) {
                Box(Modifier.width(360.dp).fillMaxHeight()) {
                    ThreadListScreen(
                        state = state,
                        onSelectThread = { id ->
                            showLinksInbox = false
                            controller.selectThread(id)
                        },
                        onRefresh = controller::refreshNow,
                        onOpenInbox = {
                            controller.selectThread(null)
                            showLinksInbox = true
                        },
                        onOpenComputers = { showComputers = true },
                        onOpenNotifications = { showNotifications = true },
                        onOpenSettings = { showSettings = true },
                        onToggleGroupByProject = {
                            controller.updatePreferences { p -> p.copy(groupByProject = !p.groupByProject) }
                        },
                    )
                }
                VerticalDivider(color = palette.line, thickness = 1.dp)
                Box(Modifier.weight(1f).fillMaxHeight().background(palette.display)) {
                    if (showLinksInbox && state.linksEnabled) {
                        LinksScreen(
                            state = state,
                            showBackButton = false,
                            onBack = { showLinksInbox = false },
                            onRefresh = controller::loadLinks,
                            onAddLink = { manualShareDraft = SharedLinkDraft() },
                            onArchiveLink = controller::archiveLink,
                        )
                    } else if (state.selectedThreadId != null) {
                        ThreadScreen(
                            state = state,
                            controller = controller,
                            showBackButton = false,
                            onBack = { controller.selectThread(null) },
                        )
                    } else {
                        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                            Text(
                                text = "Select a thread",
                                color = palette.text3,
                            )
                        }
                    }
                }
            }
        } else {
            if (showLinksInbox && state.linksEnabled) {
                BackHandler { showLinksInbox = false }
                LinksScreen(
                    state = state,
                    showBackButton = true,
                    onBack = { showLinksInbox = false },
                    onRefresh = controller::loadLinks,
                    onAddLink = { manualShareDraft = SharedLinkDraft() },
                    onArchiveLink = controller::archiveLink,
                )
            } else if (state.selectedThreadId != null) {
                BackHandler { controller.selectThread(null) }
                ThreadScreen(
                    state = state,
                    controller = controller,
                    showBackButton = true,
                    onBack = { controller.selectThread(null) },
                )
            } else {
                ThreadListScreen(
                    state = state,
                    onSelectThread = controller::selectThread,
                    onRefresh = controller::refreshNow,
                    onOpenInbox = { showLinksInbox = true },
                    onOpenComputers = { showComputers = true },
                    onOpenNotifications = { showNotifications = true },
                    onOpenSettings = { showSettings = true },
                    onToggleGroupByProject = {
                        controller.updatePreferences { p -> p.copy(groupByProject = !p.groupByProject) }
                    },
                )
            }
        }
    }

    val activeShareDraft = pendingSharedLink ?: manualShareDraft
    if (activeShareDraft != null) {
        key(activeShareDraft) {
            ShareLinkSheet(
                draft = activeShareDraft,
                state = state,
                onSave = { url, title, note, project ->
                    controller.saveLink(url = url, title = title, note = note, project = project, source = "phone")
                },
                onDismiss = {
                    if (pendingSharedLink != null) onConsumeSharedLink() else manualShareDraft = null
                },
                onSaved = { queuedOffline ->
                    val msg = if (queuedOffline) "Queued offline for Inbox" else "Saved to Inbox"
                    Toast.makeText(context, msg, Toast.LENGTH_SHORT).show()
                    if (pendingSharedLink != null) onConsumeSharedLink() else manualShareDraft = null
                },
            )
        }
    }

    if (showSettings) {
        SettingsSheet(
            state = state,
            onUpdatePrefs = controller::updatePreferences,
            onDismiss = { showSettings = false },
        )
    }
    if (showNotifications) {
        NotificationsSheet(
            state = state,
            onUpdatePrefs = controller::updatePreferences,
            onDismiss = { showNotifications = false },
        )
    }
    if (showComputers) {
        ComputersSheet(
            state = state,
            onSelectHost = {
                controller.selectHost(it)
                showComputers = false
            },
            onPairNew = {
                showComputers = false
                showPairModal = true
            },
            onRemoveHost = controller::removeHost,
            onDismiss = { showComputers = false },
        )
    }
}
