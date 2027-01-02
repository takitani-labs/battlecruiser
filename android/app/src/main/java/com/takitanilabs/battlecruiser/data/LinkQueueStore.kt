package com.takitanilabs.battlecruiser.data

import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Reply
import com.takitanilabs.battlecruiser.proto.SavedLink
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.io.File

@Immutable
data class SharedLinkDraft(
    val url: String = "",
    val title: String = "",
    val note: String = "",
)

object SharedLinkParser {
    private val urlRegex = Regex("""https?://[^\s<>"'`]+""", RegexOption.IGNORE_CASE)
    private val trailingPunctuation = Regex("""[.,;:!?)\]]+$""")

    fun parse(rawUrl: String?, rawText: String?, rawSubject: String?): SharedLinkDraft {
        val source = rawUrl?.takeIf { it.isNotBlank() } ?: rawText.orEmpty()
        val match = urlRegex.find(source)?.value ?: ""
        val found = match.replace(trailingPunctuation, "")
        val extra = if (match.isNotEmpty()) {
            rawText.orEmpty().replace(match, "").trim()
        } else {
            rawText.orEmpty().trim()
        }
        val cleanUrl = found.ifEmpty { rawUrl.orEmpty().trim() }
        val cleanTitle = rawSubject.orEmpty().trim()
        // If X/Chrome passes the same URL as subject, ignore it as title.
        val title = if (cleanTitle.equals(cleanUrl, ignoreCase = true)) "" else cleanTitle
        return SharedLinkDraft(
            url = cleanUrl,
            title = title,
            note = if (cleanUrl.isEmpty()) "" else extra,
        )
    }
}

@Immutable
@Serializable
data class QueuedLink(
    val url: String,
    val title: String? = null,
    val note: String? = null,
    val source: String = "phone",
    val project: Long? = null,
    /** Why the computer did not take it. It stays here until the computer does, or until the person throws it away. */
    val refused: String? = null,
    /** The person was told of this refusal. */
    val told: Boolean = false,
) {
    /** What was shared, without what became of it. The queue has each of these once. */
    val shared: QueuedLink get() = copy(refused = null, told = false)

    val call: DaemonCall.SaveLink get() = DaemonCall.SaveLink(url, title, note, source, project)
}

/** One line about links that the computer refused: which, or how many, and why. */
fun notSaved(links: List<QueuedLink>): String {
    val one = links.singleOrNull()
    val what = if (one == null) {
        "${Formatter.count(links.size)} links were"
    } else {
        val name = one.title?.ifBlank { null } ?: one.url.substringAfter("://")
        "\"${if (name.length > 80) name.take(79) + "…" else name}\" was"
    }
    val why = links.map { it.refused.orEmpty() }.distinct().singleOrNull()
    return if (why == null) "$what not saved, for different reasons." else "$what not saved. $why"
}

class LinkQueueStore(private val storageFile: File?) {
    companion object {
        /** The computer only says that it is not permitted, and for a link there is one reason for that. */
        const val LINKS_OFF = "Links is turned off on the computer."
    }

    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    private val lock = Any()
    private val flushing = Mutex()
    private val items = LinkedHashMap<QueuedLink, QueuedLink>().apply { loadFromDisk().forEach { put(it.shared, it) } }

    fun all(): List<QueuedLink> = synchronized(lock) { items.values.toList() }

    fun count(): Int = synchronized(lock) { items.size }

    fun enqueue(link: QueuedLink) {
        synchronized(lock) {
            if (items.putIfAbsent(link.shared, link) == null) saveToDisk()
        }
    }

    fun remove(link: QueuedLink) {
        synchronized(lock) {
            if (items.remove(link.shared) != null) saveToDisk()
        }
    }

    /**
     * Offers every link to the computer once, also those that it refused before. Two of these never run at a time, so
     * nothing goes out twice. `onAnswer` comes after each one that was taken, with what it became, or refused.
     */
    suspend fun flush(call: suspend (DaemonCall) -> CallResult<Reply>, onAnswer: (SavedLink?) -> Unit = {}) {
        flushing.withLock {
            for (link in all().map { it.shared }) {
                if (synchronized(lock) { link !in items }) continue
                when (val answer = call(link.call)) {
                    CallResult.Disconnected -> return
                    is CallResult.Err -> {
                        // It takes nothing on its way down, and the next connection asks again.
                        if (answer.error.code == "stopping") return
                        refuse(link, if (answer.error.code == "denied") LINKS_OFF else answer.error.message)
                        onAnswer(null)
                    }
                    is CallResult.Ok -> {
                        remove(link)
                        onAnswer((answer.value as? Reply.LinkReply)?.link)
                    }
                }
            }
        }
    }

    private fun refuse(link: QueuedLink, why: String) {
        synchronized(lock) {
            if (link !in items || items[link]?.refused == why) return
            items[link] = link.copy(refused = why)
            saveToDisk()
        }
    }

    /** The refusals that nobody was told of yet. After this they count as told. */
    fun takeUntold(): List<QueuedLink> = synchronized(lock) {
        val untold = items.values.filter { it.refused != null && !it.told }
        for (link in untold) items[link.shared] = link.copy(told = true)
        if (untold.isNotEmpty()) saveToDisk()
        untold
    }

    private fun loadFromDisk(): List<QueuedLink> {
        val file = storageFile ?: return emptyList()
        if (!file.exists()) return emptyList()
        return runCatching {
            json.decodeFromString<List<QueuedLink>>(file.readText())
        }.getOrElse { emptyList() }
    }

    private fun saveToDisk() {
        val file = storageFile ?: return
        val list = items.values.toList()
        runCatching {
            if (list.isEmpty()) {
                file.delete()
                return
            }
            file.parentFile?.mkdirs()
            val tmp = File(file.parentFile, "${file.name}.tmp")
            tmp.writeText(json.encodeToString(list))
            if (!tmp.renameTo(file)) {
                file.writeText(json.encodeToString(list))
                tmp.delete()
            }
        }
    }
}
