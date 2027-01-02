package com.takitanilabs.battlecruiser.data

import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Draft
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.proto.Prompt
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.proto.Reply
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.File
import java.util.UUID

@Immutable
data class DraftState(
    val mine: Prompt = Prompt(),
    val was: Prompt = Prompt(),
    val next: Prompt? = null,
    val why: String = "",
)

@Immutable
data class OutgoingMessage(
    val key: String,
    val threadId: Long,
    val request: String,
    val account: Long,
    val was: Prompt,
    val prompt: Prompt,
    val isTakeBack: Boolean = false,
    val retried: Boolean = false,
    /** Typed into a notification. It never touches the draft. */
    val isInlineReply: Boolean = false,
    /** Why the computer did not take this reply. It is kept for its words and not sent again. */
    val refused: String? = null,
)

sealed interface InlineReply {
    data class Queued(val message: OutgoingMessage) : InlineReply
    data object Blank : InlineReply
    data object TooLong : InlineReply
}

@Serializable
private data class PersistedPicture(val id: String, val width: Int, val height: Int, val bytes: Long)

@Serializable
private data class PersistedPrompt(val text: String = "", val pictures: List<PersistedPicture> = emptyList())

@Serializable
private data class PersistedDraft(
    val mine: PersistedPrompt = PersistedPrompt(),
    val was: PersistedPrompt = PersistedPrompt(),
    val next: PersistedPrompt? = null,
    val why: String = "",
)

@Serializable
private data class PersistedOutboxItem(
    val key: String,
    val threadId: Long,
    val request: String,
    val account: Long,
    val was: PersistedPrompt,
    val prompt: PersistedPrompt,
    val isTakeBack: Boolean = false,
    val retried: Boolean = false,
    val isInlineReply: Boolean = false,
    val refused: String? = null,
)

@Serializable
private data class PersistedWriting(
    val drafts: Map<Long, PersistedDraft> = emptyMap(),
    val outbox: List<PersistedOutboxItem> = emptyList(),
)

/**
 * Exact 3-way draft merge and durable offline outbox, matching `crates/bc-daemon/src/phone/page/writing.js`.
 */
object DraftMerge {
    private val IMAGE_TAG = Regex("""\[Image #(\d+)]( ?)""")

    fun same(a: Prompt, b: Prompt): Boolean =
        a.text == b.text && a.pictures.size == b.pictures.size &&
            a.pictures.indices.all { a.pictures[it].id == b.pictures[it].id }

    private fun without(list: List<Picture>, others: List<Picture>): List<Picture> {
        if (others.isEmpty()) return list
        val ids = others.mapTo(HashSet()) { it.id }
        return list.filterNot { it.id in ids }
    }

    fun retag(prompt: Prompt, all: List<Picture>): String {
        if (!prompt.text.contains("[Image #")) return prompt.text
        return IMAGE_TAG.replace(prompt.text) { m ->
            val number = m.groupValues[1].toIntOrNull() ?: return@replace m.value
            val space = m.groupValues[2]
            val picture = prompt.pictures.getOrNull(number - 1) ?: return@replace m.value
            val place = all.indexOfFirst { it.id == picture.id }
            if (place >= 0) {
                "[Image #${place + 1}]$space"
            } else {
                val at = m.range.first
                if (at == 0 || prompt.text[at - 1].isWhitespace()) "" else space
            }
        }
    }

    fun join(a: Prompt, b: Prompt): Prompt {
        val pictures = a.pictures + without(b.pictures, a.pictures)
        val textB = retag(b, pictures)
        val text = when {
            a.text.isNotEmpty() && textB.isNotEmpty() -> "${a.text}\n\n$textB"
            a.text.isNotEmpty() -> a.text
            else -> textB
        }
        return Prompt(text = text, pictures = pictures)
    }

    fun merge(was: Prompt, mine: Prompt, news: Prompt): Prompt {
        val added = without(mine.pictures, was.pictures)
        val removed = without(was.pictures, mine.pictures)
        val pictures = without(news.pictures, removed + added) + added
        val here = retag(mine, pictures)
        val there = retag(news, pictures)
        val text = when {
            mine.text == was.text -> there
            news.text != was.text && news.text != mine.text -> when {
                there.isNotEmpty() && here.isNotEmpty() -> "$there\n\n$here"
                there.isNotEmpty() -> there
                else -> here
            }
            else -> here
        }
        return Prompt(text = text, pictures = pictures)
    }
}

class WritingStore(
    private val storageFile: File?,
    private val callDaemon: suspend (DaemonCall) -> CallResult<Reply>,
    /** The computer took a reply, or said why not. A refused one stays until [told]. */
    private val onInlineReply: (OutgoingMessage) -> Unit = {},
    private val onChanged: () -> Unit,
) {
    companion object {
        const val TOO_LONG = "This text is too long to send. Put it in a file and name the file."
    }

    private val json = Json { ignoreUnknownKeys = true }
    private val lock = Any()
    private val drafts = LinkedHashMap<Long, DraftState>()
    private val loaded = HashSet<Long>()
    private val outbox = ArrayList<OutgoingMessage>()

    init {
        loadFromDisk()
    }

    fun draft(threadId: Long): DraftState = synchronized(lock) {
        drafts.getOrPut(threadId) { DraftState() }
    }

    fun isLoaded(threadId: Long): Boolean = synchronized(lock) { threadId in loaded }

    fun waitingSends(threadId: Long): List<OutgoingMessage> = synchronized(lock) {
        outbox.filter { it.threadId == threadId && !it.isTakeBack && it.refused == null }
    }

    /** Replies that came back and that nobody was told about yet. */
    fun refusedReplies(): List<OutgoingMessage> = synchronized(lock) { outbox.filter { it.refused != null } }

    /** The person has the words of this refused reply now. */
    fun told(item: OutgoingMessage) = synchronized(lock) {
        if (outbox.removeAll { it.key == item.key }) persistLocked()
    }

    fun type(threadId: Long, mine: Prompt, why: String = "") {
        synchronized(lock) {
            val current = drafts.getOrPut(threadId) { DraftState() }
            drafts[threadId] = current.copy(mine = mine, why = why)
            persistLocked()
        }
        onChanged()
    }

    fun clearError(threadId: Long) {
        synchronized(lock) {
            val current = drafts[threadId] ?: return
            if (current.why.isEmpty()) return
            drafts[threadId] = current.copy(why = "")
            persistLocked()
        }
        onChanged()
    }

    fun onDraftPush(threadId: Long, remote: Prompt) {
        val changed = synchronized(lock) {
            if (threadId !in drafts) return@synchronized false
            takeLocked(threadId, remote)
            true
        }
        if (changed) onChanged()
    }

    suspend fun loadDraft(threadId: Long) {
        synchronized(lock) { loaded.remove(threadId) }
        val answer = callDaemon(DaemonCall.GetDraft(threadId))
        val remote = (answer as? CallResult.Ok)?.value?.let { (it as? Reply.DraftReply)?.draft?.prompt }
            ?: return
        synchronized(lock) {
            loaded.add(threadId)
            takeLocked(threadId, remote)
        }
        onChanged()
        saveDraft(threadId)
    }

    suspend fun saveDraft(threadId: Long) {
        val toSend: Pair<Prompt, Prompt> = synchronized(lock) {
            val d = drafts[threadId] ?: return
            if (d.next != null || DraftMerge.same(d.mine, d.was)) return
            if (d.mine.text.toByteArray(Charsets.UTF_8).size > Protocol.MAX_PROMPT_BYTES) return
            if (outbox.any { it.threadId == threadId && !it.isInlineReply }) return
            drafts[threadId] = d.copy(next = d.mine)
            persistLocked()
            d.was to d.mine
        }
        onChanged()
        val answer = callDaemon(
            DaemonCall.SaveDraft(
                thread = threadId,
                was = toSend.first,
                prompt = Draft(prompt = toSend.second),
            ),
        )
        var shouldSaveAgain = false
        synchronized(lock) {
            val current = drafts[threadId] ?: return
            if (current.next != toSend.second) return
            when (answer) {
                CallResult.Disconnected -> return
                is CallResult.Err -> {
                    drafts[threadId] = current.copy(next = null)
                    persistLocked()
                }
                is CallResult.Ok -> {
                    val serverPrompt = (answer.value as? Reply.DraftReply)?.draft?.prompt ?: toSend.second
                    takeLocked(threadId, serverPrompt)
                    shouldSaveAgain = true
                }
            }
        }
        onChanged()
        if (shouldSaveAgain) saveDraft(threadId)
    }

    /**
     * Queues a message in the durable outbox and immediately attempts delivery.
     * Returns the queued [OutgoingMessage] if accepted, or null if blank / too long.
     */
    fun enqueueSend(threadId: Long, accountId: Long, quickReplyText: String? = null): OutgoingMessage? {
        val queued = synchronized(lock) {
            val current = drafts.getOrPut(threadId) { DraftState() }
            if (quickReplyText != null && (!loaded.contains(threadId) || !DraftMerge.same(current.mine, Prompt()))) {
                return null
            }
            val mine = if (quickReplyText != null) Prompt(text = quickReplyText) else current.mine
            if (mine.isBlank) return null
            if (mine.text.toByteArray(Charsets.UTF_8).size > Protocol.MAX_PROMPT_BYTES) {
                drafts[threadId] = current.copy(
                    why = TOO_LONG,
                )
                persistLocked()
                return@synchronized null
            }
            val request = UUID.randomUUID().toString()
            val item = OutgoingMessage(
                key = "sent${System.currentTimeMillis()}.$request",
                threadId = threadId,
                request = request,
                account = accountId,
                was = current.next ?: current.was,
                prompt = mine,
                isTakeBack = false,
            )
            outbox.add(item)
            drafts[threadId] = current.copy(mine = Prompt(), why = "")
            persistLocked()
            item
        }
        onChanged()
        return queued
    }

    /** Queues exactly this text, with an empty `was` so that the computer keeps any draft it has. */
    fun enqueueInlineReply(threadId: Long, accountId: Long, text: String): InlineReply {
        if (text.isBlank()) return InlineReply.Blank
        if (text.toByteArray(Charsets.UTF_8).size > Protocol.MAX_PROMPT_BYTES) return InlineReply.TooLong
        val item = synchronized(lock) {
            val request = UUID.randomUUID().toString()
            OutgoingMessage(
                key = "reply${System.currentTimeMillis()}.$request",
                threadId = threadId,
                request = request,
                account = accountId,
                was = Prompt(),
                prompt = Prompt(text = text),
                isInlineReply = true,
            ).also {
                outbox.add(it)
                persistLocked()
            }
        }
        onChanged()
        return InlineReply.Queued(item)
    }

    fun enqueueTakeBack(threadId: Long, request: String, prompt: Prompt): OutgoingMessage? {
        val queued = synchronized(lock) {
            if (outbox.any { it.isTakeBack && it.request == request }) return null
            val item = OutgoingMessage(
                key = "back${System.currentTimeMillis()}.${UUID.randomUUID()}",
                threadId = threadId,
                request = request,
                account = 0L,
                was = Prompt(),
                prompt = prompt,
                isTakeBack = true,
            )
            outbox.add(item)
            persistLocked()
            item
        }
        onChanged()
        return queued
    }

    /** Every draft may have changed while the computer was away. Call it before one is loaded again. */
    fun forgetLoaded() = synchronized(lock) { loaded.clear() }

    fun allQueuedForResume(): List<OutgoingMessage> = synchronized(lock) {
        val updated = outbox.map { if (it.refused == null) it.copy(retried = true) else it }
        outbox.clear()
        outbox.addAll(updated)
        persistLocked()
        updated.filter { it.refused == null }
    }

    suspend fun deliver(item: OutgoingMessage, lostCheck: suspend () -> Boolean = { false }) {
        val call = if (item.isTakeBack) {
            DaemonCall.TakeBack(thread = item.threadId, request = item.request)
        } else {
            DaemonCall.Send(
                request = item.request,
                thread = item.threadId,
                account = item.account,
                was = item.was,
                prompt = item.prompt,
            )
        }
        val answer = callDaemon(call)
        if (answer is CallResult.Disconnected) return
        if (answer is CallResult.Err && answer.error.code == "stopping") return
        if (item.isInlineReply) {
            val done = item.copy(refused = (answer as? CallResult.Err)?.error?.message)
            val first = synchronized(lock) {
                val at = outbox.indexOfFirst { it.key == item.key && it.refused == null }
                if (at >= 0) {
                    if (done.refused == null) outbox.removeAt(at) else outbox[at] = done
                    persistLocked()
                }
                at >= 0
            }
            if (first) onInlineReply(done)
            onChanged()
            return
        }
        if (lostCheck()) return

        synchronized(lock) {
            outbox.removeAll { it.key == item.key }
            val current = drafts.getOrPut(item.threadId) { DraftState() }
            val restoreToDraft = if (!item.isTakeBack) {
                answer is CallResult.Err
            } else {
                answer is CallResult.Ok || item.retried
            }
            val nextMine = if (restoreToDraft) DraftMerge.join(item.prompt, current.mine) else current.mine
            val nextWas = if (!item.isTakeBack && answer is CallResult.Ok && DraftMerge.same(current.was, item.was)) {
                Prompt()
            } else {
                current.was
            }
            val nextWhy = if (!item.isTakeBack && answer is CallResult.Err) answer.error.message else current.why
            drafts[item.threadId] = current.copy(mine = nextMine, was = nextWas, why = nextWhy)
            persistLocked()
        }
        onChanged()
        saveDraft(item.threadId)
    }

    private fun takeLocked(threadId: Long, remote: Prompt) {
        val current = drafts.getOrPut(threadId) { DraftState() }
        val mergedMine = if (current.next != null && DraftMerge.same(current.next, remote)) {
            current.mine
        } else {
            DraftMerge.merge(current.was, current.mine, remote)
        }
        drafts[threadId] = current.copy(mine = mergedMine, was = remote, next = null)
        persistLocked()
    }

    private fun persistLocked() {
        val file = storageFile ?: return
        val activeDrafts = drafts.filterValues { it.next != null || !DraftMerge.same(it.mine, it.was) }
            .mapValues { (_, d) ->
                PersistedDraft(
                    mine = d.mine.toPersisted(),
                    was = d.was.toPersisted(),
                    next = d.next?.toPersisted(),
                    why = d.why,
                )
            }
        val persisted = PersistedWriting(
            drafts = activeDrafts,
            outbox = outbox.map {
                PersistedOutboxItem(
                    key = it.key,
                    threadId = it.threadId,
                    request = it.request,
                    account = it.account,
                    was = it.was.toPersisted(),
                    prompt = it.prompt.toPersisted(),
                    isTakeBack = it.isTakeBack,
                    retried = it.retried,
                    isInlineReply = it.isInlineReply,
                    refused = it.refused,
                )
            },
        )
        runCatching {
            file.parentFile?.mkdirs()
            if (persisted.drafts.isEmpty() && persisted.outbox.isEmpty()) {
                file.delete()
            } else {
                val tmp = File(file.parentFile, "${file.name}.tmp")
                tmp.writeText(json.encodeToString(persisted))
                if (!tmp.renameTo(file)) {
                    file.writeText(tmp.readText())
                    tmp.delete()
                }
            }
        }
    }

    private fun loadFromDisk() {
        val file = storageFile ?: return
        if (!file.exists()) return
        val parsed = runCatching { json.decodeFromString<PersistedWriting>(file.readText()) }.getOrNull()
            ?: return
        for ((id, d) in parsed.drafts) {
            drafts[id] = DraftState(
                mine = d.mine.toDomain(),
                was = d.was.toDomain(),
                next = d.next?.toDomain(),
                why = d.why,
            )
        }
        for (o in parsed.outbox) {
            outbox.add(
                OutgoingMessage(
                    key = o.key,
                    threadId = o.threadId,
                    request = o.request,
                    account = o.account,
                    was = o.was.toDomain(),
                    prompt = o.prompt.toDomain(),
                    isTakeBack = o.isTakeBack,
                    retried = o.retried,
                    isInlineReply = o.isInlineReply,
                    refused = o.refused,
                ),
            )
        }
    }

    private fun Prompt.toPersisted() = PersistedPrompt(
        text = text,
        pictures = pictures.map { PersistedPicture(it.id, it.width, it.height, it.bytes) },
    )

    private fun PersistedPrompt.toDomain() = Prompt(
        text = text,
        pictures = pictures.map { Picture(it.id, it.width, it.height, it.bytes) },
    )
}
