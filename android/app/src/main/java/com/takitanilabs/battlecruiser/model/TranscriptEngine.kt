package com.takitanilabs.battlecruiser.model

import com.takitanilabs.battlecruiser.proto.Append
import com.takitanilabs.battlecruiser.proto.Change
import com.takitanilabs.battlecruiser.proto.Content
import com.takitanilabs.battlecruiser.proto.Item
import com.takitanilabs.battlecruiser.proto.Page
import com.takitanilabs.battlecruiser.proto.Transcript
import com.takitanilabs.battlecruiser.proto.Turn

/**
 * Pure immutable transcript folding matching `crates/bc-proto/src/transcript.rs` and `model.js`.
 */
object TranscriptEngine {
    private fun <T> putById(list: MutableList<T>, value: T, idOf: (T) -> Long) {
        val target = idOf(value)
        var lo = 0
        var hi = list.size - 1
        while (lo <= hi) {
            val mid = (lo + hi) ushr 1
            val cmp = idOf(list[mid]).compareTo(target)
            when {
                cmp < 0 -> lo = mid + 1
                cmp > 0 -> hi = mid - 1
                else -> {
                    list[mid] = value
                    return
                }
            }
        }
        list.add(lo, value)
    }

    private fun <T> findById(list: List<T>, target: Long, idOf: (T) -> Long): Int {
        var lo = 0
        var hi = list.size - 1
        while (lo <= hi) {
            val mid = (lo + hi) ushr 1
            val cmp = idOf(list[mid]).compareTo(target)
            when {
                cmp < 0 -> lo = mid + 1
                cmp > 0 -> hi = mid - 1
                else -> return mid
            }
        }
        return -1
    }

    fun apply(transcript: Transcript, change: Change): Transcript {
        val floor = transcript.page.more ?: Long.MIN_VALUE
        val turns = transcript.page.turns.toMutableList()
        val items = transcript.page.items.toMutableList()

        for (turn in change.turns) {
            if (turn.id >= floor || findById(turns, turn.id) { it.id } >= 0) {
                putById(turns, turn) { it.id }
            }
        }
        for (item in change.items) {
            if (item.id >= floor) {
                putById(items, item) { it.id }
            }
        }
        for (removedId in change.removed) {
            val idx = findById(items, removedId) { it.id }
            if (idx >= 0) items.removeAt(idx)
        }
        return Transcript(
            page = transcript.page.copy(turns = turns, items = items),
            live = change.live ?: transcript.live,
        )
    }

    /**
     * Returns updated [Transcript], or `null` when out of step (UTF-8 byte offset mismatch or missing item),
     * signaling the caller to re-open the thread cleanly.
     */
    fun append(transcript: Transcript, append: Append): Transcript? {
        val floor = transcript.page.more ?: Long.MIN_VALUE
        if (append.item < floor) return transcript
        val items = transcript.page.items
        val idx = findById(items, append.item) { it.id }
        if (idx < 0) return null
        val item = items[idx]
        val nextContent = when (val c = item.content) {
            is Content.Text -> {
                if (c.text.toByteArray(Charsets.UTF_8).size.toLong() != append.at) return null
                Content.Text(c.text + append.text)
            }
            is Content.Thinking -> {
                if (c.text.toByteArray(Charsets.UTF_8).size.toLong() != append.at) return null
                Content.Thinking(c.text + append.text)
            }
            else -> return null
        }
        val updated = items.toMutableList()
        updated[idx] = item.copy(content = nextContent)
        return transcript.copy(page = transcript.page.copy(items = updated))
    }

    fun prepend(transcript: Transcript, older: Page): Transcript {
        val turns = ArrayList<Turn>(older.turns.size + transcript.page.turns.size).apply {
            addAll(older.turns)
            addAll(transcript.page.turns)
        }
        val items = ArrayList<Item>(older.items.size + transcript.page.items.size).apply {
            addAll(older.items)
            addAll(transcript.page.items)
        }
        return transcript.copy(page = Page(turns = turns, items = items, more = older.more))
    }

    /**
     * Keeps already-loaded older turns across reconnects when the new snapshot overlaps seamlessly.
     */
    fun reopen(before: Transcript?, fresh: Transcript): Transcript {
        val from = fresh.page.more ?: return fresh
        if (before == null) return fresh
        val last = maxOf(
            before.page.turns.lastOrNull()?.id ?: Long.MIN_VALUE,
            before.page.items.lastOrNull()?.id ?: Long.MIN_VALUE,
        )
        if (last < from) return fresh
        val oldTurns = before.page.turns.filter { it.id < from }
        val oldItems = before.page.items.filter { it.id < from }
        if (oldTurns.isEmpty() && oldItems.isEmpty()) return fresh
        return prepend(fresh, Page(turns = oldTurns, items = oldItems, more = before.page.more))
    }
}
