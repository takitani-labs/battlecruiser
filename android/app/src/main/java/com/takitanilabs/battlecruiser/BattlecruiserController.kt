package com.takitanilabs.battlecruiser

import android.content.Context
import android.graphics.Bitmap
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.audio.VoiceRecorder
import com.takitanilabs.battlecruiser.audio.VoiceState
import com.takitanilabs.battlecruiser.data.AppPreferences
import com.takitanilabs.battlecruiser.data.CredentialVault
import com.takitanilabs.battlecruiser.data.DraftState
import com.takitanilabs.battlecruiser.data.LinkQueueStore
import com.takitanilabs.battlecruiser.data.OutgoingMessage
import com.takitanilabs.battlecruiser.data.PictureCache
import com.takitanilabs.battlecruiser.data.PreferencesStore
import com.takitanilabs.battlecruiser.data.QueuedLink
import com.takitanilabs.battlecruiser.data.SnapshotCache
import com.takitanilabs.battlecruiser.data.WritingStore
import com.takitanilabs.battlecruiser.model.RowsBuilder
import com.takitanilabs.battlecruiser.model.TranscriptEngine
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
import com.takitanilabs.battlecruiser.proto.ThreadState
import com.takitanilabs.battlecruiser.proto.Transcript
import com.takitanilabs.battlecruiser.service.BattlecruiserService
import com.takitanilabs.battlecruiser.service.NotificationHelper
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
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

@Immutable
data class UiState(
    val hosts: List<HostConfig> = emptyList(),
    val activeHost: HostConfig? = null,
    val linkState: LinkState = LinkState.Disconnected,
    val accounts: Map<Long, Account> = emptyMap(),
    val projects: Map<Long, Project> = emptyMap(),
    val threads: Map<Long, ThreadInfo> = emptyMap(),
    val offFeatures: Set<String> = emptySet(),
    val linksInbox: Long = 0L,
    val savedLinks: List<SavedLink> = emptyList(),
    val linksLoaded: Boolean = false,
    val linksLoading: Boolean = false,
    val linksError: String? = null,
    val queuedLinksCount: Int = 0,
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
) {
    val isConnected: Boolean get() = linkState is LinkState.Connected
    val dictationAvailable: Boolean get() = "dictation" !in offFeatures
    val quickRepliesEnabled: Boolean get() = "quick_replies" !in offFeatures
    val nextPromptEnabled: Boolean get() = "next_prompt" !in offFeatures
    val linksEnabled: Boolean get() = "links" !in offFeatures
    val selectedThread: ThreadInfo? get() = selectedThreadId?.let { threads[it] }
}

class BattlecruiserController(
    private val context: Context,
    private val vault: CredentialVault,
    private val snapshotCache: SnapshotCache,
    val pictureCache: PictureCache,
    private val preferencesStore: PreferencesStore,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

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
    private val seenTurns = HashMap<Long, Long>()
    private var lastRenderedKeys: Set<String> = emptySet()

    private var saveDraftJob: Job? = null
    private var saveSnapshotJob: Job? = null
    private var seenJob: Job? = null
    private var quickReplySeq: Long = 0L
    private var watchGeneration: Long = 0L

    private val _uiState = MutableStateFlow(UiState(preferences = preferencesStore.state.value))
    val uiState: StateFlow<UiState> = _uiState.asStateFlow()

    private val link = DaemonLink(http, scope, onConnected = { onSocketOpen() })

    private var writingStore: WritingStore = createWritingStore(null)
    private var linkQueueStore: LinkQueueStore = createLinkQueueStore(null)

    private val voiceRecorder = VoiceRecorder(
        scope = scope,
        callDaemon = { call -> link.call(call) },
        onTranscribed = { threadId, text, translationError ->
            val current = writingStore.draft(threadId).mine
            val sep = if (current.text.isEmpty() || current.text.last().isWhitespace()) "" else " "
            val merged = current.copy(text = "${current.text}$sep$text ")
            val why = translationError?.let { "Not translated. $it" } ?: ""
            writingStore.type(threadId, merged, why)
            scope.launch { writingStore.saveDraft(threadId) }
        },
    )

    init {
        NotificationHelper.ensureChannels(context)
        val hosts = vault.loadHosts()
        val prefs = preferencesStore.state.value
        val active = hosts.firstOrNull { it.id == prefs.activeHostId } ?: hosts.firstOrNull()
        if (active != null) {
            writingStore = createWritingStore(active.id)
            linkQueueStore = createLinkQueueStore(active.id)
            val cached = snapshotCache.loadShell(active.id)
            _uiState.update {
                it.copy(
                    hosts = hosts,
                    activeHost = active,
                    accounts = cached?.accounts?.associateBy { a -> a.id }.orEmpty(),
                    projects = cached?.projects?.associateBy { p -> p.id }.orEmpty(),
                    threads = cached?.threads?.associateBy { t -> t.id }.orEmpty(),
                    offFeatures = cached?.off.orEmpty(),
                    linksInbox = cached?.linksInbox ?: 0L,
                    queuedLinksCount = linkQueueStore.count(),
                )
            }
            link.connect(active)
        } else {
            _uiState.update { it.copy(hosts = hosts, activeHost = null) }
        }

        scope.launch {
            link.state.collect { st ->
                _uiState.update { it.copy(linkState = st) }
            }
        }
        scope.launch {
            link.pushes.collect { msg ->
                handlePush(msg)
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
        return WritingStore(
            storageFile = file,
            callDaemon = { call -> link.call(call) },
            onChanged = { syncDraftToUi() },
        )
    }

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
            _uiState.value.selectedThreadId?.let { NotificationHelper.cancelThread(context, it) }
        } else if (!preferencesStore.state.value.backgroundService) {
            // Keep brief grace period; OkHttp handles idle cleanly and Android reclaims sockets if needed.
        }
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
            val hosts = vault.upsertHost(result.host)
            preferencesStore.update { it.copy(activeHostId = result.host.id) }
            switchToHostInternal(result.host, hosts)
        }
        return result
    }

    fun selectHost(hostId: String) {
        val hosts = _uiState.value.hosts
        val target = hosts.firstOrNull { it.id == hostId } ?: return
        if (target.id == _uiState.value.activeHost?.id) return
        preferencesStore.update { it.copy(activeHostId = target.id) }
        switchToHostInternal(target, hosts)
    }

    fun removeHost(hostId: String) {
        val wasActive = _uiState.value.activeHost?.id == hostId
        snapshotCache.clearHost(hostId)
        val updated = vault.removeHost(hostId)
        if (!wasActive) {
            _uiState.update { it.copy(hosts = updated) }
            return
        }
        val next = updated.firstOrNull()
        preferencesStore.update { it.copy(activeHostId = next?.id) }
        if (next != null) {
            switchToHostInternal(next, updated)
        } else {
            link.disconnect()
            if (preferencesStore.state.value.backgroundService) {
                BattlecruiserService.stop(context)
            }
            heldTranscripts.clear()
            linkQueueStore = createLinkQueueStore(null)
            _uiState.update {
                it.copy(
                    hosts = emptyList(),
                    activeHost = null,
                    accounts = emptyMap(),
                    projects = emptyMap(),
                    threads = emptyMap(),
                    offFeatures = emptySet(),
                    linksInbox = 0L,
                    savedLinks = emptyList(),
                    linksLoaded = false,
                    linksLoading = false,
                    linksError = null,
                    queuedLinksCount = 0,
                    selectedThreadId = null,
                    transcript = null,
                    bodies = emptyMap(),
                    quickReplies = emptyList(),
                )
            }
        }
    }

    private fun switchToHostInternal(host: HostConfig, hosts: List<HostConfig>) {
        voiceRecorder.cancel()
        heldTranscripts.clear()
        openKeysByThread.clear()
        dismissedSuggestions.clear()
        writingStore = createWritingStore(host.id)
        linkQueueStore = createLinkQueueStore(host.id)
        val cached = snapshotCache.loadShell(host.id)
        _uiState.update {
            it.copy(
                hosts = hosts,
                activeHost = host,
                accounts = cached?.accounts?.associateBy { a -> a.id }.orEmpty(),
                projects = cached?.projects?.associateBy { p -> p.id }.orEmpty(),
                threads = cached?.threads?.associateBy { t -> t.id }.orEmpty(),
                offFeatures = cached?.off.orEmpty(),
                linksInbox = cached?.linksInbox ?: 0L,
                savedLinks = emptyList(),
                linksLoaded = false,
                linksLoading = false,
                linksError = null,
                queuedLinksCount = linkQueueStore.count(),
                selectedThreadId = null,
                transcript = null,
                openingThread = false,
                threadError = null,
                bodies = emptyMap(),
                quickReplies = emptyList(),
                openKeys = emptySet(),
            )
        }
        link.connect(host)
    }

    fun selectThread(threadId: Long?) {
        val prev = _uiState.value.selectedThreadId
        if (prev == threadId) return
        if (prev != null) {
            voiceRecorder.leaveThread(prev)
            scope.launch { link.call(DaemonCall.Close(prev)) }
        }
        lastRenderedKeys = emptySet()
        seenJob?.cancel()

        if (threadId == null) {
            _uiState.update {
                it.copy(
                    selectedThreadId = null,
                    transcript = null,
                    openingThread = false,
                    threadError = null,
                    quickReplies = emptyList(),
                    openKeys = emptySet(),
                )
            }
            return
        }

        NotificationHelper.cancelThread(context, threadId)
        val cached = heldTranscripts[threadId]
        val openKeys = openKeysByThread.getOrPut(threadId) { LinkedHashSet() }
        _uiState.update {
            it.copy(
                selectedThreadId = threadId,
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
        scope.launch {
            followThread(threadId)
            loadQuickReplies(threadId)
        }
    }

    fun toggleFold(key: String) {
        val threadId = _uiState.value.selectedThreadId ?: return
        val set = openKeysByThread.getOrPut(threadId) { LinkedHashSet() }
        if (!set.remove(key)) set.add(key)
        _uiState.update { it.copy(openKeys = set.toSet()) }
    }

    fun updateRenderedKeys(keys: Set<String>, following: Boolean) {
        val threadId = _uiState.value.selectedThreadId ?: return
        val transcript = _uiState.value.transcript ?: return
        val set = openKeysByThread.getOrPut(threadId) { LinkedHashSet() }
        val rows = RowsBuilder.build(
            transcript = transcript,
            accounts = _uiState.value.accounts,
            openKeys = set,
            waitingLocal = _uiState.value.waitingSends,
            now = System.currentTimeMillis(),
        )
        if (RowsBuilder.protect(lastRenderedKeys, rows, set, following)) {
            _uiState.update { it.copy(openKeys = set.toSet()) }
        }
        lastRenderedKeys = keys
    }

    fun loadOlderIfNeeded() {
        val st = _uiState.value
        val threadId = st.selectedThreadId ?: return
        val more = st.transcript?.page?.more ?: return
        if (st.loadingOlder || st.openingThread) return
        _uiState.update { it.copy(loadingOlder = true) }
        scope.launch {
            val res = link.call(DaemonCall.Older(threadId, more))
            val older = (res as? CallResult.Ok)?.value?.let { (it as? Reply.Older)?.page }
            if (older != null && _uiState.value.selectedThreadId == threadId) {
                val cur = heldTranscripts[threadId] ?: _uiState.value.transcript
                if (cur != null) {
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
        scope.launch {
            val res = link.call(DaemonCall.Body(itemId, partIndex))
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

    fun updateDraftText(text: String) {
        val threadId = _uiState.value.selectedThreadId ?: return
        val cur = writingStore.draft(threadId).mine
        if (cur.text == text) return
        writingStore.type(threadId, cur.copy(text = text))
        saveDraftJob?.cancel()
        saveDraftJob = scope.launch {
            delay(500L)
            writingStore.saveDraft(threadId)
        }
    }

    fun acceptSuggestion(text: String) {
        val threadId = _uiState.value.selectedThreadId ?: return
        val cur = writingStore.draft(threadId).mine
        writingStore.type(threadId, cur.copy(text = text))
        scope.launch { writingStore.saveDraft(threadId) }
    }

    fun dismissSuggestion(turnId: Long) {
        val threadId = _uiState.value.selectedThreadId ?: return
        dismissedSuggestions[threadId] = turnId
        _uiState.update { it.copy(dismissedSuggestionTurn = turnId) }
    }

    fun sendDraft(quickReplyText: String? = null) {
        val st = _uiState.value
        val thread = st.selectedThread ?: return
        if (voiceRecorder.isActiveFor(thread.id)) {
            voiceRecorder.stopAndTranscribe()
            return
        }
        val queued = writingStore.enqueueSend(thread.id, thread.config.account, quickReplyText) ?: return
        scope.launch { writingStore.deliver(queued) }
    }

    fun sendInlineReply(threadId: Long, accountId: Long, text: String) {
        val queued = writingStore.enqueueSend(threadId, accountId, quickReplyText = null)
        if (queued == null) {
            val prev = writingStore.draft(threadId).mine
            writingStore.type(threadId, Prompt(text = text))
            val sent = writingStore.enqueueSend(threadId, accountId)
            if (prev.text.isNotEmpty() || prev.pictures.isNotEmpty()) {
                writingStore.type(threadId, prev)
            }
            if (sent != null) {
                scope.launch { writingStore.deliver(sent) }
            }
        } else {
            scope.launch { writingStore.deliver(queued) }
        }
    }

    fun takeBack(request: String, prompt: Prompt) {
        val threadId = _uiState.value.selectedThreadId ?: return
        val queued = writingStore.enqueueTakeBack(threadId, request, prompt) ?: return
        scope.launch { writingStore.deliver(queued) }
    }

    fun stopTurn() {
        val threadId = _uiState.value.selectedThreadId ?: return
        scope.launch { link.call(DaemonCall.Stop(threadId, force = false)) }
    }

    suspend fun answerAsk(askId: Long, answer: Answer): String? {
        val threadId = _uiState.value.selectedThreadId ?: return "No thread open."
        return when (val res = link.call(DaemonCall.AnswerAsk(threadId, askId, answer))) {
            is CallResult.Ok -> null
            is CallResult.Err -> if (res.error.code == "gone") null else res.error.message
            CallResult.Disconnected -> "The answer may not have arrived. Try again."
        }
    }

    fun markSeenIfBottom(following: Boolean) {
        val st = _uiState.value
        val thread = st.selectedThread ?: return
        val turn = st.transcript?.page?.turns?.lastOrNull() ?: return
        if (!following || turn.end == null || !st.foreground || !st.isConnected) return
        if (seenTurns[thread.id] == turn.id && !thread.unseen) return

        seenJob?.cancel()
        seenJob = scope.launch {
            delay(1_000L)
            val nowSt = _uiState.value
            if (nowSt.selectedThreadId != thread.id || !nowSt.foreground) return@launch
            val res = link.call(DaemonCall.Seen(thread.id, turn.id))
            if (res is CallResult.Ok) {
                seenTurns[thread.id] = turn.id
            }
        }
    }

    fun toggleVoice() {
        val threadId = _uiState.value.selectedThreadId ?: return
        if (!_uiState.value.dictationAvailable) return
        voiceRecorder.start(threadId)
    }

    fun stopVoice() = voiceRecorder.stopAndTranscribe()
    fun retryVoice() = voiceRecorder.retry()
    fun cancelVoice() = voiceRecorder.cancel()

    fun loadLinks() {
        if (!_uiState.value.linksEnabled) return
        _uiState.update { it.copy(linksLoading = true, linksError = null) }
        scope.launch {
            when (val res = link.call(DaemonCall.Links)) {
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

    suspend fun saveLink(
        url: String,
        title: String? = null,
        note: String? = null,
        project: Long? = null,
        source: String = "phone",
    ): SaveLinkOutcome {
        val cleanUrl = url.trim()
        if (cleanUrl.isEmpty()) return SaveLinkOutcome.Error("Enter a link URL.")
        val cleanTitle = title?.trim()?.takeIf { it.isNotEmpty() }
        val cleanNote = note?.trim()?.takeIf { it.isNotEmpty() }
        val call = DaemonCall.SaveLink(
            url = cleanUrl,
            title = cleanTitle,
            note = cleanNote,
            source = source,
            project = project,
        )
        if (_uiState.value.isConnected) {
            when (val res = link.call(call)) {
                is CallResult.Ok -> {
                    (res.value as? Reply.LinkReply)?.link?.let { upsertSavedLink(it) }
                    return SaveLinkOutcome.Saved
                }
                is CallResult.Err -> return SaveLinkOutcome.Error(res.error.message)
                CallResult.Disconnected -> {}
            }
        }
        linkQueueStore.enqueue(
            QueuedLink(
                url = cleanUrl,
                title = cleanTitle,
                note = cleanNote,
                source = source,
                project = project,
            ),
        )
        _uiState.update { it.copy(queuedLinksCount = linkQueueStore.count()) }
        return SaveLinkOutcome.QueuedOffline
    }

    fun archiveLink(id: Long) {
        scope.launch {
            when (val res = link.call(DaemonCall.UpdateLink(id = id, archived = true))) {
                is CallResult.Ok -> {
                    (res.value as? Reply.LinkReply)?.link?.let { upsertSavedLink(it) }
                    _uiState.update { it.copy(linksError = null) }
                }
                is CallResult.Err -> _uiState.update { it.copy(linksError = res.error.message) }
                CallResult.Disconnected -> _uiState.update { it.copy(linksError = "Not connected.") }
            }
        }
    }

    fun deleteLink(id: Long) {
        scope.launch {
            when (val res = link.call(DaemonCall.DeleteLink(id = id))) {
                is CallResult.Ok -> {
                    _uiState.update { st ->
                        val next = st.savedLinks.filterNot { it.id == id }
                        st.copy(savedLinks = next, linksError = null)
                    }
                }
                is CallResult.Err -> _uiState.update { it.copy(linksError = res.error.message) }
                CallResult.Disconnected -> _uiState.update { it.copy(linksError = "Not connected.") }
            }
        }
    }

    private suspend fun flushQueuedLinks() {
        val pending = linkQueueStore.all()
        if (pending.isEmpty() || !_uiState.value.isConnected) return
        val remaining = mutableListOf<QueuedLink>()
        for (item in pending) {
            val res = link.call(
                DaemonCall.SaveLink(
                    url = item.url,
                    title = item.title,
                    note = item.note,
                    source = item.source,
                    project = item.project,
                ),
            )
            when (res) {
                is CallResult.Ok -> (res.value as? Reply.LinkReply)?.link?.let { upsertSavedLink(it) }
                is CallResult.Err -> {}
                CallResult.Disconnected -> remaining.add(item)
            }
        }
        linkQueueStore.replaceAll(remaining)
        _uiState.update { it.copy(queuedLinksCount = remaining.size) }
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

    private fun onSocketOpen() {
        val gen = ++watchGeneration
        scope.launch {
            val watchRes = link.call(DaemonCall.Watch)
            val shell = (watchRes as? CallResult.Ok)?.value?.let { (it as? Reply.ShellReply)?.shell }
                ?: return@launch
            if (gen != watchGeneration) return@launch

            val activeId = _uiState.value.activeHost?.id
            if (activeId != null) {
                saveSnapshotDebounced(activeId, shell)
            }
            _uiState.update {
                it.copy(
                    accounts = shell.accounts.associateBy { a -> a.id },
                    projects = shell.projects.associateBy { p -> p.id },
                    threads = shell.threads.associateBy { t -> t.id },
                    offFeatures = shell.off,
                    linksInbox = shell.linksInbox,
                )
            }
            if ("dictation" in shell.off) {
                voiceRecorder.onDictationDisabled()
            } else {
                voiceRecorder.onReconnected()
            }

            launch { flushQueuedLinks() }
            if (_uiState.value.linksLoaded && "links" !in shell.off) {
                loadLinks()
            }

            val selected = _uiState.value.selectedThreadId
            val openLost = if (selected != null) {
                !followThread(selected)
            } else {
                false
            }
            if (selected != null) {
                loadQuickReplies(selected)
            }

            for (pending in writingStore.allQueuedForResume()) {
                launch { writingStore.deliver(pending) { openLost } }
            }
        }
    }

    private suspend fun followThread(threadId: Long): Boolean {
        _uiState.update {
            if (it.selectedThreadId == threadId) it.copy(openingThread = true, threadError = null) else it
        }
        val res = link.call(DaemonCall.Open(threadId))
        if (_uiState.value.selectedThreadId != threadId) return true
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
                writingStore.loadDraft(threadId)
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
        val res = link.call(DaemonCall.QuickReplies(thread.project))
        val list = (res as? CallResult.Ok)?.value?.let { (it as? Reply.QuickReplies)?.list } ?: return
        if (seq != quickReplySeq || _uiState.value.selectedThreadId != threadId || !_uiState.value.quickRepliesEnabled) return
        _uiState.update { it.copy(quickReplies = list) }
    }

    private fun handlePush(msg: ServerMsg) {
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
                scheduleSnapshotSave()
            }
            is ServerMsg.ThreadMsg -> {
                val previous = _uiState.value.threads[msg.thread.id]
                _uiState.update { it.copy(threads = it.threads + (msg.thread.id to msg.thread)) }
                scheduleSnapshotSave()
                maybeNotifyTransition(previous, msg.thread)
            }
            is ServerMsg.DraftMsg -> {
                val tid = msg.threadId ?: return
                writingStore.onDraftPush(tid, msg.draft.prompt)
            }
            is ServerMsg.OffMsg -> {
                val prevOff = _uiState.value.offFeatures
                val reloadReplies = "quick_replies" in prevOff && "quick_replies" !in msg.features
                _uiState.update { st ->
                    val threads = if ("next_prompt" in msg.features) {
                        st.threads.mapValues { (_, t) -> t.copy(suggestion = null) }
                    } else {
                        st.threads
                    }
                    st.copy(
                        offFeatures = msg.features,
                        threads = threads,
                        quickReplies = if ("quick_replies" in msg.features) emptyList() else st.quickReplies,
                    )
                }
                if ("dictation" in msg.features) voiceRecorder.onDictationDisabled()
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

    private fun maybeNotifyTransition(before: ThreadInfo?, after: ThreadInfo) {
        if (after.closed != null) return
        val st = _uiState.value
        val prefs = st.preferences
        // Suppress if user is actively looking at this thread in the foreground.
        if (st.foreground && st.selectedThreadId == after.id) return

        val projectName = st.projects[after.project]?.name.orEmpty()
        val becameNeedsYou = after.needsYou && before?.needsYou != true
        if (becameNeedsYou && prefs.notifyAsks) {
            val body = if (after.state is ThreadState.Approval) {
                "Waiting for your approval"
            } else {
                "Has a question for you"
            }
            NotificationHelper.notifyThread(context, after, projectName, body, needsYou = true, quiet = false)
            return
        }

        val wasWorking = before?.state is ThreadState.Working
        val nowFinished = after.unseen && !after.needsYou && after.state !is ThreadState.Working
        if (wasWorking && nowFinished && prefs.notifyEnds) {
            val (body, quiet) = when (after.state) {
                ThreadState.Idle -> "Done" to false
                ThreadState.Background -> "Running in the background" to true
                ThreadState.Failed -> "Failed" to false
                is ThreadState.Limited -> "Reached usage limit" to false
                else -> "Updated" to false
            }
            NotificationHelper.notifyThread(context, after, projectName, body, needsYou = false, quiet = quiet)
        }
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
            if (st.activeHost?.id != hostId) return@launch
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

    private fun saveSnapshotDebounced(hostId: String, shell: Shell) {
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
