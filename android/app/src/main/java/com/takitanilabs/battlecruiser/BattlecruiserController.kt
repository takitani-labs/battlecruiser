package com.takitanilabs.battlecruiser

import android.content.Context
import android.graphics.Bitmap
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.view.accessibility.AccessibilityManager
import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.audio.VoiceRecorder
import com.takitanilabs.battlecruiser.audio.VoiceState
import com.takitanilabs.battlecruiser.data.AppPreferences
import com.takitanilabs.battlecruiser.data.CredentialVault
import com.takitanilabs.battlecruiser.data.DraftState
import com.takitanilabs.battlecruiser.data.InlineReply
import com.takitanilabs.battlecruiser.data.LinkQueueStore
import com.takitanilabs.battlecruiser.data.OutgoingMessage
import com.takitanilabs.battlecruiser.data.PerComputer
import com.takitanilabs.battlecruiser.data.PictureCache
import com.takitanilabs.battlecruiser.data.PreferencesStore
import com.takitanilabs.battlecruiser.data.QueuedLink
import com.takitanilabs.battlecruiser.data.SnapshotCache
import com.takitanilabs.battlecruiser.data.WritingStore
import com.takitanilabs.battlecruiser.data.notSaved
import com.takitanilabs.battlecruiser.model.RowsBuilder
import com.takitanilabs.battlecruiser.model.TranscriptEngine
import com.takitanilabs.battlecruiser.model.TranscriptRow
import com.takitanilabs.battlecruiser.nav.Entry
import com.takitanilabs.battlecruiser.nav.NavInput
import com.takitanilabs.battlecruiser.nav.NavMemory
import com.takitanilabs.battlecruiser.nav.Navigator
import com.takitanilabs.battlecruiser.nav.NextThread
import com.takitanilabs.battlecruiser.nav.ReadReceipts
import com.takitanilabs.battlecruiser.nav.ThreadActions
import com.takitanilabs.battlecruiser.net.DaemonLink
import com.takitanilabs.battlecruiser.net.HostConfig
import com.takitanilabs.battlecruiser.net.LinkState
import com.takitanilabs.battlecruiser.net.PairOutcome
import com.takitanilabs.battlecruiser.net.PairingClient
import com.takitanilabs.battlecruiser.proto.Account
import com.takitanilabs.battlecruiser.proto.Answer
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Project
import com.takitanilabs.battlecruiser.proto.Prompt
import com.takitanilabs.battlecruiser.proto.QuickReply
import com.takitanilabs.battlecruiser.proto.Reply
import com.takitanilabs.battlecruiser.proto.SavedLink
import com.takitanilabs.battlecruiser.proto.ServerMsg
import com.takitanilabs.battlecruiser.proto.Shell
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.Transcript
import com.takitanilabs.battlecruiser.service.BattlecruiserService
import com.takitanilabs.battlecruiser.service.NotificationHelper
import com.takitanilabs.battlecruiser.service.ThreadAddress
import com.takitanilabs.battlecruiser.service.ThreadAlerts
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.OkHttpClient
import java.io.File
import java.util.concurrent.TimeUnit

@Immutable
data class BodyEntry(
    val text: String = "",
    val loadedBytes: Long = -1L,
    val loading: Boolean = false,
    val error: String? = null,
    val visibleLines: Int = 40,
)

sealed interface SaveLinkOutcome {
    data object Saved : SaveLinkOutcome
    data object QueuedOffline : SaveLinkOutcome
    data class Error(val message: String) : SaveLinkOutcome
}

/** Where the threads on screen come from. */
enum class ShellSource { None, Cached, Live }

@Immutable
data class UiState(
    val hosts: List<HostConfig> = emptyList(),
    val activeHost: HostConfig? = null,
    val linkState: LinkState = LinkState.Disconnected,
    val shell: ShellSource = ShellSource.None,
    val stripOrder: Int = 0,
    /** The Links inbox shows where a conversation would. */
    val linksOpen: Boolean = false,
    val accounts: Map<Long, Account> = emptyMap(),
    val projects: Map<Long, Project> = emptyMap(),
    val threads: Map<Long, ThreadInfo> = emptyMap(),
    val offFeatures: Set<String> = emptySet(),
    val linksInbox: Long = 0L,
    val savedLinks: List<SavedLink> = emptyList(),
    val linksLoaded: Boolean = false,
    val linksLoading: Boolean = false,
    val linksError: String? = null,
    val queuedLinks: List<QueuedLink> = emptyList(),
    val selectedThreadId: Long? = null,
    val openingThread: Boolean = false,
    val threadError: String? = null,
    val transcript: Transcript? = null,
    val loadingOlder: Boolean = false,
    val openKeys: Set<String> = emptySet(),
    val bodies: Map<String, BodyEntry> = emptyMap(),
    val draft: DraftState = DraftState(),
    val draftLoaded: Boolean = false,
    val waitingSends: List<OutgoingMessage> = emptyList(),
    val quickReplies: List<QuickReply> = emptyList(),
    val dismissedSuggestionTurn: Long? = null,
    val voice: VoiceState = VoiceState(),
    val preferences: AppPreferences = AppPreferences(),
    val foreground: Boolean = false,
    /** Something lies over the conversation: a sheet, a menu, a question or a picture. */
    val covered: Boolean = false,
) {
    val isConnected: Boolean get() = linkState is LinkState.Connected
    val dictationAvailable: Boolean get() = "dictation" !in offFeatures
    val quickRepliesEnabled: Boolean get() = "quick_replies" !in offFeatures
    val nextPromptEnabled: Boolean get() = "next_prompt" !in offFeatures
    val linksEnabled: Boolean get() = "links" !in offFeatures
    val selectedThread: ThreadInfo? get() = selectedThreadId?.let { threads[it] }

    /** The queued ones that the computer did not take when it was asked last. */
    val refusedLinks: List<QueuedLink> get() = queuedLinks.filter { it.refused != null }

    /** If the person can read this conversation now. */
    fun shows(thread: Long): Boolean = selectedThreadId == thread && foreground && !covered

    fun navInput() = NavInput(activeHost?.id, accounts, projects, threads, shell != ShellSource.None, stripOrder)
}

class BattlecruiserController(
    private val context: Context,
    private val vault: CredentialVault,
    private val snapshotCache: SnapshotCache,
    val pictureCache: PictureCache,
    private val preferencesStore: PreferencesStore,
    navMemory: NavMemory,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    val navigator = Navigator(scope, Dispatchers.Default, navMemory)
    val actions = ThreadActions(
        scope = scope,
        title = { _uiState.value.threads[it]?.title.orEmpty() },
        call = { call -> link.call(call, _uiState.value.activeHost?.id) },
        put = { thread -> if (_uiState.value.selectedThreadId == thread) selectThread(null) },
        noticeMs = ::noticeMs,
    )

    private val receipts = ReadReceipts(
        scope = scope,
        watched = { _uiState.value.shows(it) },
        send = { thread, turn -> link.call(DaemonCall.Seen(thread, turn), _uiState.value.activeHost?.id) is CallResult.Ok },
    )

    val http: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(0, TimeUnit.MILLISECONDS)
        .writeTimeout(30, TimeUnit.SECONDS)
        .pingInterval(25, TimeUnit.SECONDS)
        .build()

    val pairingClient = PairingClient(http)

    private val heldTranscripts = LinkedHashMap<Long, Transcript>(12, 0.75f, true)
    private val dismissedSuggestions = HashMap<Long, Long>()
    private val openKeysByThread = HashMap<Long, MutableSet<String>>()
    private var lastRenderedKeys: Set<String> = emptySet()

    private var saveDraftJob: Job? = null
    private var saveSnapshotJob: Job? = null
    private var quickReplySeq: Long = 0L
    private var watchGeneration: Long = 0L

    private val _uiState = MutableStateFlow(UiState(preferences = preferencesStore.state.value))
    val uiState: StateFlow<UiState> = _uiState.asStateFlow()

    private val link = DaemonLink(http, scope, onConnected = { host -> scope.launch { onSocketOpen(host) } })

    /** Changes with the computer and with its pairing. What was asked of the one before must not end up in the lists of this one. */
    private var hostEpoch = 0
    private var openSeq = 0L
    private var orderAtNextShell = true
    private var away = false
    private val entry = Entry()
    private var voiceStore: WritingStore? = null

    private val writingStores = PerComputer(::createWritingStore)
    private val linkQueues = PerComputer(::createLinkQueueStore)
    private var writingStore: WritingStore = writingStores.of(null)
    private var linkQueueStore: LinkQueueStore = linkQueues.of(null)

    private val voiceRecorder = VoiceRecorder(
        scope = scope,
        callDaemon = { call -> link.call(call) },
        onTranscribed = { threadId, text, translationError ->
            val store = voiceStore ?: writingStore
            val current = store.draft(threadId).mine
            val sep = if (current.text.isEmpty() || current.text.last().isWhitespace()) "" else " "
            val merged = current.copy(text = "${current.text}$sep$text ")
            val why = translationError?.let { "Not translated. $it" } ?: ""
            store.type(threadId, merged, why)
            scope.launch { store.saveDraft(threadId) }
        },
    )

    init {
        NotificationHelper.ensureChannels(context)
        val hosts = vault.loadHosts()
        val prefs = preferencesStore.state.value
        val active = hosts.firstOrNull { it.id == prefs.activeHostId } ?: hosts.firstOrNull()
        navigator.showHost(active?.id)
        _uiState.update { it.copy(hosts = hosts, activeHost = active) }
        navigator.follow(_uiState.map { it.navInput() })
        if (active != null) {
            writingStore = writingStores.of(active.id)
            linkQueueStore = linkQueues.of(active.id)
            _uiState.update { it.copy(queuedLinks = linkQueueStore.all()) }
            loadCachedShell(active.id)
            link.connect(active)
        }

        scope.launch {
            link.state.collect { st ->
                _uiState.update { it.copy(linkState = st) }
                if (st is LinkState.Connected) receipts.again()
            }
        }
        scope.launch {
            link.pushes.collect { push ->
                if (push.host == _uiState.value.activeHost) handlePush(push.host.id, push.msg)
            }
        }
        scope.launch {
            voiceRecorder.state.collect { vs ->
                _uiState.update { it.copy(voice = vs) }
            }
        }
        scope.launch {
            preferencesStore.state.collect { p ->
                _uiState.update { it.copy(preferences = p) }
            }
        }
        registerNetworkCallback()
    }

    private fun createWritingStore(hostId: String?): WritingStore {
        val file = hostId?.let { File(context.filesDir, "writing_${it.filter(Char::isLetterOrDigit)}.json") }
        lateinit var store: WritingStore
        store = WritingStore(
            storageFile = file,
            callDaemon = { call -> if (hostId == null) CallResult.Disconnected else link.call(call, hostId) },
            onInlineReply = { reply ->
                if (store.waitingSends(reply.threadId).none { it.isInlineReply }) {
                    NotificationHelper.cancelReplyWaits(context, ThreadAddress(hostId.orEmpty(), reply.threadId))
                }
                if (reply.refused != null) tellRefused(hostId.orEmpty(), store)
            },
            onChanged = { if (store === writingStore) syncDraftToUi() },
        )
        return store
    }

    /** The list is there before the computer answers. What the computer said in the meantime is newer. */
    private fun loadCachedShell(hostId: String) {
        val epoch = hostEpoch
        scope.launch {
            val cached = withContext(Dispatchers.IO) { snapshotCache.loadShell(hostId) } ?: return@launch
            if (epoch != hostEpoch || _uiState.value.shell != ShellSource.None) return@launch
            _uiState.update { it.withShell(cached, ShellSource.Cached, takeOrder = true) }
            enter()
        }
    }

    private fun UiState.withShell(from: Shell, source: ShellSource, takeOrder: Boolean) = copy(
        shell = source,
        stripOrder = if (takeOrder) stripOrder + 1 else stripOrder,
        accounts = from.accountsById,
        projects = from.projectsById,
        threads = from.threadsById,
        offFeatures = from.off,
        linksInbox = from.linksInbox,
        linksOpen = linksOpen && "links" !in from.off,
    )

    private fun createLinkQueueStore(hostId: String?): LinkQueueStore {
        val file = hostId?.let { File(context.filesDir, "link_queue_${it.filter(Char::isLetterOrDigit)}.json") }
        return LinkQueueStore(file)
    }

    fun ensureConnected() {
        val active = _uiState.value.activeHost ?: return
        link.connect(active)
    }

    fun setForeground(isForeground: Boolean) {
        _uiState.update { it.copy(foreground = isForeground) }
        if (isForeground) {
            link.checkHealth()
            receipts.again()
            selectedAddress()?.let { NotificationHelper.cancelThread(context, it) }
            for (host in _uiState.value.hosts) tellRefused(host.id, writingStores.of(host.id))
            tellNotSaved()
        }
    }

    /** What could not be told stays in the store until the app is in front again. */
    private fun tellRefused(hostId: String, store: WritingStore) {
        for (reply in store.refusedReplies()) {
            val at = ThreadAddress(hostId, reply.threadId)
            if (replyFailed(at, reply.refused.orEmpty(), reply.prompt.text)) store.told(reply)
        }
    }

    fun setCovered(covered: Boolean) {
        if (covered == _uiState.value.covered) return
        _uiState.update { it.copy(covered = covered) }
        if (covered) return
        receipts.again()
        tellNotSaved()
    }

    /** The app came back on screen. The strip shows what is newest now, and keeps that order until the next time. */
    fun cameToFront() {
        if (!away) return
        away = false
        orderAtNextShell = !_uiState.value.isConnected
        _uiState.update { it.copy(stripOrder = it.stripOrder + 1) }
    }

    fun wentToBack() {
        away = true
    }

    /** Longer for who asked Android for more time to read and to act. */
    private fun noticeMs(): Long {
        val usual = 6_000
        val access = context.getSystemService(AccessibilityManager::class.java) ?: return usual.toLong()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val controls = AccessibilityManager.FLAG_CONTENT_TEXT or AccessibilityManager.FLAG_CONTENT_CONTROLS
            return access.getRecommendedTimeoutMillis(usual, controls).toLong()
        }
        return if (access.isTouchExplorationEnabled) Long.MAX_VALUE else usual.toLong()
    }

    private fun selectedAddress(): ThreadAddress? {
        val st = _uiState.value
        return ThreadAddress(st.activeHost?.id ?: return null, st.selectedThreadId ?: return null)
    }

    fun refreshNow() {
        link.reconnectNow()
    }

    suspend fun pairHost(rawAddress: String, rawCode: String): PairOutcome {
        val parsed = PairingClient.parseTarget(rawAddress, rawCode)
            ?: return PairOutcome.Failure("Enter a valid Tailscale address (for example desk.tail1234.ts.net:7447).")
        val code = parsed.code
            ?: return PairOutcome.Failure("Enter the 8-character pairing code from Battlecruiser.")
        val result = pairingClient.pair(parsed.baseUrl, parsed.label, code)
        if (result is PairOutcome.Success) {
            val (hosts, host) = vault.upsertHost(result.host)
            preferencesStore.update { it.copy(activeHostId = host.id) }
            showHost(host, hosts)
        }
        return result
    }

    fun selectHost(hostId: String) {
        val hosts = _uiState.value.hosts
        val target = hosts.firstOrNull { it.id == hostId } ?: return
        if (target.id == _uiState.value.activeHost?.id) return
        preferencesStore.update { it.copy(activeHostId = target.id) }
        showHost(target, hosts)
    }

    fun removeHost(hostId: String) {
        val wasActive = _uiState.value.activeHost?.id == hostId
        scope.launch(Dispatchers.IO) { snapshotCache.clearHost(hostId) }
        NotificationHelper.cancelHost(context, hostId)
        val updated = vault.removeHost(hostId)
        if (!wasActive) {
            navigator.forget(hostId)
            _uiState.update { it.copy(hosts = updated) }
            return
        }
        val next = updated.firstOrNull()
        preferencesStore.update { it.copy(activeHostId = next?.id) }
        showHost(next, updated)
        navigator.forget(hostId)
        if (next == null && preferencesStore.state.value.backgroundService) BattlecruiserService.stop(context)
    }

    private fun showHost(host: HostConfig?, hosts: List<HostConfig>) {
        hostEpoch++
        openSeq++
        entry.drop()
        orderAtNextShell = true
        receipts.reset()
        saveSnapshotJob?.cancel()
        voiceRecorder.cancel()
        heldTranscripts.clear()
        openKeysByThread.clear()
        dismissedSuggestions.clear()
        lastRenderedKeys = emptySet()
        actions.reset()
        writingStore = writingStores.of(host?.id)
        writingStore.forgetLoaded()
        linkQueueStore = linkQueues.of(host?.id)
        navigator.showHost(host?.id)
        _uiState.update {
            UiState(
                hosts = hosts,
                activeHost = host,
                linkState = it.linkState,
                stripOrder = it.stripOrder + 1,
                queuedLinks = linkQueueStore.all(),
                preferences = it.preferences,
                foreground = it.foreground,
                covered = it.covered,
            )
        }
        if (host == null) {
            link.disconnect()
        } else {
            loadCachedShell(host.id)
            link.connect(host)
        }
    }

    /** Opens what a notification is about, and only on the computer that it came from. */
    fun openThread(at: ThreadAddress) {
        actions.leave()
        entry.ask(at)
        enter()
    }

    /** True when it opened a conversation. */
    private fun enter(): Boolean = when (val step = entry.next(_uiState.value)) {
        Entry.Step.Wait -> false
        is Entry.Step.Switch -> {
            selectHost(step.to.hostId)
            // A change of computer drops what was asked for, which is right only when a person chose it.
            entry.ask(step.to)
            enter()
        }
        is Entry.Step.Open -> {
            navigator.revealThread(step.thread.project, step.thread.id)
            selectThread(step.thread.id)
            true
        }
        is Entry.Step.Refuse -> {
            actions.say(step.why)
            false
        }
    }

    fun openLinks() {
        selectThread(null)
        _uiState.update { it.copy(linksOpen = it.linksEnabled) }
    }

    fun closeLinks() = _uiState.update { it.copy(linksOpen = false) }

    /** One tap to the next thread that waits for the person, or to the neighbour when none does. */
    fun nextThread(): NextThread? {
        val st = _uiState.value
        return navigator.next(st.selectedThreadId, st.preferences.conversationTabs)
    }

    fun selectThread(threadId: Long?, byStep: Boolean = false) {
        entry.drop()
        val prev = _uiState.value.selectedThreadId
        if (prev == threadId) {
            if (threadId != null) closeLinks()
            return
        }
        val epoch = hostEpoch
        if (prev != null) {
            voiceRecorder.leaveThread(prev)
            scope.launch { link.call(DaemonCall.Close(prev), _uiState.value.activeHost?.id) }
            saveDraftJob?.cancel()
            scope.launch { writingStore.saveDraft(prev) }
        }
        openSeq++
        lastRenderedKeys = emptySet()
        receipts.leave()
        navigator.opened(threadId, _uiState.value.threads[threadId]?.project, byStep)

        if (threadId == null) {
            _uiState.update {
                it.copy(
                    selectedThreadId = null,
                    transcript = null,
                    openingThread = false,
                    threadError = null,
                    quickReplies = emptyList(),
                    openKeys = emptySet(),
                    waitingSends = emptyList(),
                )
            }
            return
        }

        val cached = heldTranscripts[threadId]
        val openKeys = openKeysByThread.getOrPut(threadId) { LinkedHashSet() }
        _uiState.update {
            it.copy(
                selectedThreadId = threadId,
                linksOpen = false,
                transcript = cached,
                openingThread = true,
                threadError = null,
                loadingOlder = false,
                openKeys = openKeys.toSet(),
                quickReplies = emptyList(),
                dismissedSuggestionTurn = dismissedSuggestions[threadId],
                draft = writingStore.draft(threadId),
                draftLoaded = writingStore.isLoaded(threadId),
                waitingSends = writingStore.waitingSends(threadId),
            )
        }
        selectedAddress()?.let { NotificationHelper.cancelThread(context, it) }
        scope.launch {
            followThread(threadId)
            if (epoch == hostEpoch) loadQuickReplies(threadId)
        }
    }

    fun toggleFold(key: String) {
        val threadId = _uiState.value.selectedThreadId ?: return
        val set = openKeysByThread.getOrPut(threadId) { LinkedHashSet() }
        if (!set.remove(key)) set.add(key)
        _uiState.update { it.copy(openKeys = set.toSet()) }
    }

    /** `rows` are those on screen, so nothing has to be built a second time to know what came and went. */
    fun updateRenderedRows(threadId: Long, rows: List<TranscriptRow>, following: Boolean) {
        if (_uiState.value.selectedThreadId != threadId) return
        val set = openKeysByThread.getOrPut(threadId) { LinkedHashSet() }
        if (RowsBuilder.protect(lastRenderedKeys, rows, set, following)) {
            _uiState.update { it.copy(openKeys = set.toSet()) }
        }
        lastRenderedKeys = rows.mapTo(HashSet(rows.size * 2)) { it.key }
    }

    fun loadOlderIfNeeded() {
        val st = _uiState.value
        val threadId = st.selectedThreadId ?: return
        val more = st.transcript?.page?.more ?: return
        if (st.loadingOlder || st.openingThread) return
        _uiState.update { it.copy(loadingOlder = true) }
        val seq = openSeq
        scope.launch {
            val res = link.call(DaemonCall.Older(threadId, more), st.activeHost?.id)
            if (seq != openSeq) return@launch
            val older = (res as? CallResult.Ok)?.value?.let { (it as? Reply.Older)?.page }
            if (older != null && _uiState.value.selectedThreadId == threadId) {
                val cur = heldTranscripts[threadId] ?: _uiState.value.transcript
                // A reconnect may have brought these in the meantime.
                if (cur != null && cur.page.more == more) {
                    val updated = TranscriptEngine.prepend(cur, older)
                    heldTranscripts[threadId] = updated
                    _uiState.update { it.copy(transcript = updated, loadingOlder = false) }
                    return@launch
                }
            }
            _uiState.update { it.copy(loadingOlder = false) }
        }
    }

    fun ensurePartBody(itemId: Long, partIndex: Int, expectedBytes: Long) {
        val key = "$itemId.$partIndex"
        val cur = _uiState.value.bodies[key]
        if (cur != null && (cur.loading || cur.loadedBytes == expectedBytes)) return
        val next = (cur ?: BodyEntry()).copy(loading = true, error = null)
        putBody(key, next)
        val epoch = hostEpoch
        scope.launch {
            val res = link.call(DaemonCall.Body(itemId, partIndex))
            if (epoch != hostEpoch) return@launch
            when (res) {
                is CallResult.Ok -> {
                    val text = (res.value as? Reply.Body)?.text ?: ""
                    val updated = (_uiState.value.bodies[key] ?: BodyEntry()).copy(
                        text = text,
                        loadedBytes = expectedBytes,
                        loading = false,
                        error = null,
                    )
                    putBody(key, updated)
                }
                is CallResult.Err -> {
                    val prev = _uiState.value.bodies[key] ?: BodyEntry()
                    putBody(
                        key,
                        prev.copy(
                            loading = false,
                            error = if (prev.loadedBytes < 0) res.error.message else null,
                        ),
                    )
                }
                CallResult.Disconnected -> {
                    val prev = _uiState.value.bodies[key] ?: BodyEntry()
                    putBody(
                        key,
                        prev.copy(
                            loading = false,
                            error = if (prev.loadedBytes < 0) "No response from computer. Tap to try again." else null,
                        ),
                    )
                }
            }
        }
    }

    fun expandPartLines(itemId: Long, partIndex: Int) {
        val key = "$itemId.$partIndex"
        val cur = _uiState.value.bodies[key] ?: return
        putBody(key, cur.copy(visibleLines = (cur.visibleLines * 10).coerceAtMost(1_000_000)))
    }

    private fun putBody(key: String, entry: BodyEntry) {
        _uiState.update { st ->
            val map = LinkedHashMap(st.bodies)
            if (map.size > 50 && key !in map) {
                val oldest = map.keys.firstOrNull()
                if (oldest != null) map.remove(oldest)
            }
            map[key] = entry
            st.copy(bodies = map)
        }
    }

    suspend fun loadPicture(id: String, small: Boolean): Bitmap? =
        pictureCache.get(id, small) { call -> link.call(call) }

    /** The computer and the thread are those of the field that was typed into, which may be on its way out. */
    fun updateDraftText(hostId: String?, threadId: Long, text: String) {
        if (hostId != _uiState.value.activeHost?.id) return
        val store = writingStore
        val cur = store.draft(threadId).mine
        if (cur.text == text) return
        store.type(threadId, cur.copy(text = text))
        saveDraftJob?.cancel()
        saveDraftJob = scope.launch {
            delay(500L)
            store.saveDraft(threadId)
        }
    }

    /** Null when it is of another computer than the one that is open now. */
    fun draftText(hostId: String?, threadId: Long): String? =
        if (hostId == _uiState.value.activeHost?.id) writingStore.draft(threadId).mine.text else null

    fun acceptSuggestion(threadId: Long, text: String) {
        val store = writingStore
        val cur = store.draft(threadId).mine
        store.type(threadId, cur.copy(text = text))
        scope.launch { store.saveDraft(threadId) }
    }

    fun dismissSuggestion(threadId: Long, turnId: Long) {
        dismissedSuggestions[threadId] = turnId
        if (_uiState.value.selectedThreadId == threadId) {
            _uiState.update { it.copy(dismissedSuggestionTurn = turnId) }
        }
    }

    fun sendDraft(threadId: Long, quickReplyText: String? = null) {
        val thread = _uiState.value.threads[threadId] ?: return
        if (voiceRecorder.isActiveFor(thread.id)) {
            voiceRecorder.stopAndTranscribe()
            return
        }
        val store = writingStore
        val queued = store.enqueueSend(thread.id, thread.config.account, quickReplyText) ?: return
        scope.launch { store.deliver(queued) }
    }

    /**
     * Sends what was typed into a notification, as it was typed and to the computer that the notification came from.
     * While another computer is connected it waits in the outbox of its own.
     */
    fun sendInlineReply(at: ThreadAddress, accountId: Long, text: String, done: () -> Unit = {}) {
        NotificationHelper.cancelThread(context, at)
        val st = _uiState.value
        val host = st.hosts.firstOrNull { it.id == at.hostId }
        if (host == null) {
            replyFailed(at, "This phone is no longer paired with that computer.", text)
            return done()
        }
        val store = writingStores.of(host.id)
        when (val reply = store.enqueueInlineReply(at.threadId, accountId, text)) {
            InlineReply.Blank -> done()
            InlineReply.TooLong -> {
                replyFailed(at, WritingStore.TOO_LONG, text.take(2_000))
                done()
            }
            is InlineReply.Queued -> {
                scope.launch {
                    val sending = launch { withTimeoutOrNull(8_000L) { store.deliver(reply.message) } }
                    NotificationHelper.cancelReplied(context, at)
                    val waits = store.waitingSends(at.threadId).any { it.key == reply.message.key }
                    if (waits && host.id != _uiState.value.activeHost?.id) {
                        NotificationHelper.notifyReplyWaits(context, at, host.label, text)
                    }
                    sending.join()
                    done()
                }
            }
        }
    }

    private fun replyFailed(at: ThreadAddress, why: String, reply: String): Boolean {
        val title = _uiState.value.let { if (it.activeHost?.id == at.hostId) it.threads[at.threadId]?.title else null }
        return NotificationHelper.notifyReplyFailed(context, at, title.orEmpty(), why, reply)
    }

    fun takeBack(threadId: Long, request: String, prompt: Prompt) {
        val store = writingStore
        val queued = store.enqueueTakeBack(threadId, request, prompt) ?: return
        scope.launch { store.deliver(queued) }
    }

    fun stopTurn(threadId: Long) {
        scope.launch { link.call(DaemonCall.Stop(threadId, force = false), _uiState.value.activeHost?.id) }
    }

    suspend fun answerAsk(threadId: Long, askId: Long, answer: Answer): String? {
        val host = _uiState.value.activeHost?.id ?: return "No computer is connected."
        return when (val res = link.call(DaemonCall.AnswerAsk(threadId, askId, answer), host)) {
            is CallResult.Ok -> null
            is CallResult.Err -> if (res.error.code == "gone") null else res.error.message
            CallResult.Disconnected -> "The answer may not have arrived. Try again."
        }
    }

    fun markSeenIfBottom(threadId: Long, following: Boolean) {
        val st = _uiState.value
        val thread = st.selectedThread?.takeIf { it.id == threadId } ?: return
        val turn = st.transcript?.page?.turns?.lastOrNull()
        if (following && turn?.end != null) receipts.atEnd(thread.id, turn.id, thread.unseen) else receipts.leave()
    }

    fun toggleVoice(threadId: Long) {
        if (!_uiState.value.dictationAvailable) return
        voiceStore = writingStore
        voiceRecorder.start(threadId)
    }

    fun stopVoice() = voiceRecorder.stopAndTranscribe()
    fun retryVoice() = voiceRecorder.retry()
    fun cancelVoice() = voiceRecorder.cancel()

    fun loadLinks() {
        if (!_uiState.value.linksEnabled) return
        _uiState.update { it.copy(linksLoading = true, linksError = null) }
        val epoch = hostEpoch
        scope.launch {
            val res = link.call(DaemonCall.Links, _uiState.value.activeHost?.id)
            if (epoch != hostEpoch) return@launch
            when (res) {
                is CallResult.Ok -> {
                    val list = (res.value as? Reply.LinksReply)?.list.orEmpty()
                    _uiState.update {
                        it.copy(
                            savedLinks = list,
                            linksLoaded = true,
                            linksLoading = false,
                            linksError = null,
                            linksInbox = list.count { l -> !l.archived }.toLong(),
                        )
                    }
                }
                is CallResult.Err -> {
                    _uiState.update { it.copy(linksLoading = false, linksError = res.error.message) }
                }
                CallResult.Disconnected -> {
                    _uiState.update { it.copy(linksLoading = false, linksError = "Not connected.") }
                }
            }
        }
    }

    /** `host` is the computer that the project was chosen on. */
    suspend fun saveLink(url: String, title: String?, note: String?, host: String?, project: Long?): SaveLinkOutcome =
        scope.async {
            if (host == _uiState.value.activeHost?.id) {
                saveLinkNow(url, title, note, project, source = "phone")
            } else {
                SaveLinkOutcome.Error("Another computer was chosen in the meantime. Look at the project and save again.")
            }
        }.await()

    /** Not in the scope of the sheet, which may be gone before the answer comes. */
    private suspend fun saveLinkNow(
        url: String,
        title: String?,
        note: String?,
        project: Long?,
        source: String,
    ): SaveLinkOutcome {
        val item = QueuedLink(
            url = url.trim(),
            title = title?.trim()?.takeIf { it.isNotEmpty() },
            note = note?.trim()?.takeIf { it.isNotEmpty() },
            source = source,
            project = project,
        )
        if (item.url.isEmpty()) return SaveLinkOutcome.Error("Enter a link URL.")
        // The project is a number of this computer, and another one may be chosen before the answer comes.
        val host = _uiState.value.activeHost?.id
        val epoch = hostEpoch
        val queue = linkQueueStore
        if (_uiState.value.isConnected) {
            when (val res = link.call(item.call, host)) {
                is CallResult.Ok -> {
                    if (epoch == hostEpoch) (res.value as? Reply.LinkReply)?.link?.let { upsertSavedLink(it) }
                    return SaveLinkOutcome.Saved
                }
                is CallResult.Err -> return SaveLinkOutcome.Error(res.error.message)
                CallResult.Disconnected -> {}
            }
        }
        queue.enqueue(item)
        showQueue(queue)
        return SaveLinkOutcome.QueuedOffline
    }

    fun archiveLink(id: Long) = changeLink(DaemonCall.UpdateLink(id = id, archived = true)) { reply ->
        (reply as? Reply.LinkReply)?.link?.let { upsertSavedLink(it) }
    }

    fun deleteLink(id: Long) = changeLink(DaemonCall.DeleteLink(id = id)) {
        _uiState.update { st -> st.copy(savedLinks = st.savedLinks.filterNot { it.id == id }) }
    }

    private fun changeLink(call: DaemonCall, done: (Reply) -> Unit) {
        val epoch = hostEpoch
        scope.launch {
            val res = link.call(call, _uiState.value.activeHost?.id)
            // The links of another computer have the same numbers.
            if (epoch != hostEpoch) return@launch
            if (res is CallResult.Ok) done(res.value)
            val error = when (res) {
                is CallResult.Ok -> null
                is CallResult.Err -> res.error.message
                CallResult.Disconnected -> "Not connected."
            }
            _uiState.update { it.copy(linksError = error) }
        }
    }

    /** With each connection, when Links is turned on again, and when the person asks. Never again by itself. */
    private suspend fun flushQueuedLinks() {
        val queue = linkQueueStore
        val host = _uiState.value.activeHost?.id
        queue.flush({ link.call(it, host) }) { saved ->
            if (queue === linkQueueStore && saved != null) upsertSavedLink(saved)
            showQueue(queue)
        }
        tellNotSaved()
    }

    private fun showQueue(queue: LinkQueueStore) {
        if (queue === linkQueueStore) _uiState.update { it.copy(queuedLinks = queue.all()) }
    }

    /** Once for each refusal, and only when somebody is there to read it. */
    private fun tellNotSaved() {
        if (!_uiState.value.foreground || _uiState.value.covered) return
        val links = linkQueueStore.takeUntold().ifEmpty { return }
        actions.say(notSaved(links), links = true)
    }

    /** The person looks at the refused links, so the list itself says what came of it. Null when all were taken. */
    suspend fun retryLinks(): String? = scope.async {
        val queue = linkQueueStore
        flushQueuedLinks()
        queue.takeUntold()
        when {
            !_uiState.value.isConnected -> "Not connected. They go out when the computer is back."
            queue.all().any { it.refused != null } -> "The computer still does not take them."
            else -> null
        }
    }.await()

    fun discardLink(item: QueuedLink) {
        linkQueueStore.remove(item)
        showQueue(linkQueueStore)
    }

    private fun upsertSavedLink(link: SavedLink) {
        _uiState.update { st ->
            val list = st.savedLinks.toMutableList()
            val idx = list.indexOfFirst { it.id == link.id }
            if (idx >= 0) list[idx] = link else list.add(0, link)
            st.copy(savedLinks = list)
        }
    }

    fun updatePreferences(transform: (AppPreferences) -> AppPreferences) {
        val before = preferencesStore.state.value
        preferencesStore.update(transform)
        val after = preferencesStore.state.value
        if (before.backgroundService != after.backgroundService) {
            if (after.backgroundService && _uiState.value.activeHost != null) {
                BattlecruiserService.start(context)
            } else {
                BattlecruiserService.stop(context)
            }
        }
    }

    private suspend fun onSocketOpen(hostId: String) {
        if (_uiState.value.activeHost?.id != hostId) return
        val epoch = hostEpoch
        val gen = ++watchGeneration
        val store = writingStore
        coroutineScope {
            val watchRes = link.call(DaemonCall.Watch, hostId)
            val shell = (watchRes as? CallResult.Ok)?.value?.let { (it as? Reply.ShellReply)?.shell }
                ?: return@coroutineScope
            if (gen != watchGeneration || epoch != hostEpoch) return@coroutineScope

            saveSnapshot(hostId, shell)
            _uiState.update { it.withShell(shell, ShellSource.Live, takeOrder = orderAtNextShell) }
            orderAtNextShell = false
            navigator.reconcile { project ->
                project in shell.projectsById || shell.threads.any { it.project == project }
            }
            NotificationHelper.cancelInactive(context, hostId) { shell.threadsById[it]?.isOpen == true }
            store.forgetLoaded()
            val opens = enter()
            if ("dictation" in shell.off) {
                voiceRecorder.onDictationDisabled()
            } else {
                voiceRecorder.onReconnected()
            }

            launch { flushQueuedLinks() }
            if (_uiState.value.let { it.linksLoaded || it.linksOpen }) loadLinks()

            val selected = _uiState.value.selectedThreadId
            val openLost = if (selected != null && !opens) {
                !followThread(selected)
            } else {
                false
            }
            if (selected != null && !opens) {
                loadQuickReplies(selected)
            }

            if (epoch != hostEpoch) return@coroutineScope
            for (pending in store.allQueuedForResume()) {
                launch { store.deliver(pending) { openLost } }
            }
        }
    }

    private suspend fun followThread(threadId: Long): Boolean {
        val epoch = hostEpoch
        val seq = ++openSeq
        val store = writingStore
        _uiState.update {
            if (it.selectedThreadId == threadId) it.copy(openingThread = true, loadingOlder = false, threadError = null) else it
        }
        val res = link.call(DaemonCall.Open(threadId), _uiState.value.activeHost?.id)
        // Only the last answer fits the changes that follow it.
        if (epoch != hostEpoch || seq != openSeq || _uiState.value.selectedThreadId != threadId) return true
        return when (res) {
            is CallResult.Ok -> {
                val fresh = (res.value as? Reply.Opened)?.transcript ?: return true
                val merged = TranscriptEngine.reopen(heldTranscripts[threadId], fresh)
                if (heldTranscripts.size >= 8 && threadId !in heldTranscripts) {
                    heldTranscripts.entries.firstOrNull()?.let { heldTranscripts.remove(it.key) }
                }
                heldTranscripts[threadId] = merged
                _uiState.update {
                    it.copy(
                        transcript = merged,
                        openingThread = false,
                        threadError = null,
                    )
                }
                store.loadDraft(threadId)
                true
            }
            is CallResult.Err -> {
                _uiState.update { it.copy(openingThread = false, threadError = res.error.message) }
                true
            }
            CallResult.Disconnected -> {
                _uiState.update { it.copy(openingThread = false) }
                false
            }
        }
    }

    private suspend fun loadQuickReplies(threadId: Long) {
        val seq = ++quickReplySeq
        val st = _uiState.value
        val thread = st.threads[threadId] ?: return
        if (!st.quickRepliesEnabled) return
        val res = link.call(DaemonCall.QuickReplies(thread.project), st.activeHost?.id)
        val list = (res as? CallResult.Ok)?.value?.let { (it as? Reply.QuickReplies)?.list } ?: return
        if (seq != quickReplySeq || _uiState.value.activeHost?.id != st.activeHost?.id) return
        if (_uiState.value.selectedThreadId != threadId || !_uiState.value.quickRepliesEnabled) return
        _uiState.update { it.copy(quickReplies = list) }
    }

    private fun handlePush(hostId: String, msg: ServerMsg) {
        when (msg) {
            is ServerMsg.AccountMsg -> {
                _uiState.update { it.copy(accounts = it.accounts + (msg.account.id to msg.account)) }
                scheduleSnapshotSave()
            }
            is ServerMsg.ProjectMsg -> {
                _uiState.update { it.copy(projects = it.projects + (msg.project.id to msg.project)) }
                scheduleSnapshotSave()
            }
            is ServerMsg.ProjectGone -> {
                _uiState.update { it.copy(projects = it.projects - msg.projectId) }
                navigator.reconcile { project ->
                    val st = _uiState.value
                    project in st.projects || st.threads.values.any { it.project == project }
                }
                scheduleSnapshotSave()
            }
            is ServerMsg.ThreadMsg -> {
                val previous = _uiState.value.threads[msg.thread.id]
                _uiState.update { it.copy(threads = it.threads + (msg.thread.id to msg.thread)) }
                scheduleSnapshotSave()
                notifyTransition(hostId, previous, msg.thread)
            }
            is ServerMsg.DraftMsg -> {
                val tid = msg.threadId ?: return
                writingStore.onDraftPush(tid, msg.draft.prompt)
            }
            is ServerMsg.OffMsg -> {
                val prevOff = _uiState.value.offFeatures
                val reloadReplies = "quick_replies" in prevOff && "quick_replies" !in msg.features
                val linksBack = "links" in prevOff && "links" !in msg.features
                _uiState.update { st ->
                    val threads = if ("next_prompt" in msg.features) {
                        st.threads.mapValues { (_, t) -> t.copy(suggestion = null) }
                    } else {
                        st.threads
                    }
                    st.copy(
                        offFeatures = msg.features,
                        linksOpen = st.linksOpen && "links" !in msg.features,
                        threads = threads,
                        quickReplies = if ("quick_replies" in msg.features) emptyList() else st.quickReplies,
                    )
                }
                if ("dictation" in msg.features) voiceRecorder.onDictationDisabled()
                if (linksBack) scope.launch { flushQueuedLinks() }
                if (reloadReplies) {
                    _uiState.value.selectedThreadId?.let { tid -> scope.launch { loadQuickReplies(tid) } }
                }
            }
            ServerMsg.QuickRepliesChanged -> {
                _uiState.value.selectedThreadId?.let { tid -> scope.launch { loadQuickReplies(tid) } }
            }
            is ServerMsg.ChangeMsg -> {
                val st = _uiState.value
                if (st.openingThread || st.selectedThreadId != msg.change.thread) return
                val current = heldTranscripts[msg.change.thread] ?: return
                val updated = TranscriptEngine.apply(current, msg.change)
                heldTranscripts[msg.change.thread] = updated
                _uiState.update { it.copy(transcript = updated) }
            }
            is ServerMsg.AppendMsg -> {
                val st = _uiState.value
                if (st.openingThread || st.selectedThreadId != msg.append.thread) return
                val current = heldTranscripts[msg.append.thread] ?: return
                val updated = TranscriptEngine.append(current, msg.append)
                if (updated != null) {
                    heldTranscripts[msg.append.thread] = updated
                    _uiState.update { it.copy(transcript = updated) }
                } else {
                    scope.launch { followThread(msg.append.thread) }
                }
            }
            is ServerMsg.LinkMsg -> {
                upsertSavedLink(msg.link)
            }
            is ServerMsg.LinkGone -> {
                _uiState.update { st -> st.copy(savedLinks = st.savedLinks.filterNot { it.id == msg.id }) }
            }
            is ServerMsg.LinksInbox -> {
                _uiState.update { it.copy(linksInbox = msg.count) }
                scheduleSnapshotSave()
            }
            ServerMsg.Stopping, is ServerMsg.Welcome, is ServerMsg.Refused, is ServerMsg.ReplyMsg, is ServerMsg.Ignored -> {}
        }
    }

    private fun notifyTransition(hostId: String, before: ThreadInfo?, after: ThreadInfo) {
        val at = ThreadAddress(hostId, after.id)
        if (!after.isOpen) {
            if (before == null || before.isOpen) NotificationHelper.cancelThread(context, at)
            return
        }
        val st = _uiState.value
        // Suppress if user is actively looking at this thread in the foreground.
        if (st.foreground && st.selectedThreadId == after.id) return
        val alert = ThreadAlerts.of(before, after, st.preferences.notifyAsks, st.preferences.notifyEnds) ?: return
        NotificationHelper.notifyThread(context, at, after, st.projects[after.project]?.name.orEmpty(), alert)
    }

    private fun syncDraftToUi() {
        val tid = _uiState.value.selectedThreadId ?: return
        _uiState.update {
            it.copy(
                draft = writingStore.draft(tid),
                draftLoaded = writingStore.isLoaded(tid),
                waitingSends = writingStore.waitingSends(tid),
            )
        }
    }

    private fun scheduleSnapshotSave() {
        val hostId = _uiState.value.activeHost?.id ?: return
        saveSnapshotJob?.cancel()
        saveSnapshotJob = scope.launch(Dispatchers.IO) {
            delay(1_000L)
            val st = _uiState.value
            // A new pairing of the same computer starts with nothing, and that is not what it has.
            if (st.activeHost?.id != hostId || st.shell == ShellSource.None) return@launch
            snapshotCache.saveShell(
                hostId,
                Shell(
                    off = st.offFeatures,
                    accounts = st.accounts.values.toList(),
                    projects = st.projects.values.toList(),
                    threads = st.threads.values.toList(),
                    linksInbox = st.linksInbox,
                ),
            )
        }
    }

    private fun saveSnapshot(hostId: String, shell: Shell) {
        scope.launch(Dispatchers.IO) {
            snapshotCache.saveShell(hostId, shell)
        }
    }

    private fun registerNetworkCallback() {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return
        val req = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .build()
        runCatching {
            cm.registerNetworkCallback(
                req,
                object : ConnectivityManager.NetworkCallback() {
                    override fun onAvailable(network: Network) {
                        link.checkHealth()
                    }
                },
            )
        }
    }
}
