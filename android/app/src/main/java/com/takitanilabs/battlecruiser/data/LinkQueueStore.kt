package com.takitanilabs.battlecruiser.data

import androidx.compose.runtime.Immutable
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.io.File

@Immutable
data class SharedLinkDraft(
    val url: String = "",
    val title: String = "",
    val note: String = "",
    val fromShareIntent: Boolean = false,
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
            fromShareIntent = true,
        )
    }
}

@Serializable
data class QueuedLink(
    val url: String,
    val title: String? = null,
    val note: String? = null,
    val source: String = "phone",
    val project: Long? = null,
)

class LinkQueueStore(private val storageFile: File?) {
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    private val lock = Any()
    private var items: MutableList<QueuedLink> = loadFromDisk().toMutableList()

    fun all(): List<QueuedLink> = synchronized(lock) { items.toList() }

    fun count(): Int = synchronized(lock) { items.size }

    fun enqueue(link: QueuedLink) {
        synchronized(lock) {
            items.add(link)
            saveToDisk(items)
        }
    }

    fun replaceAll(remaining: List<QueuedLink>) {
        synchronized(lock) {
            items = remaining.toMutableList()
            saveToDisk(items)
        }
    }

    private fun loadFromDisk(): List<QueuedLink> {
        val file = storageFile ?: return emptyList()
        if (!file.exists()) return emptyList()
        return runCatching {
            json.decodeFromString<List<QueuedLink>>(file.readText())
        }.getOrElse { emptyList() }
    }

    private fun saveToDisk(list: List<QueuedLink>) {
        val file = storageFile ?: return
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
