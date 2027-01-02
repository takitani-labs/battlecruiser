package com.takitanilabs.battlecruiser.nav

import androidx.compose.runtime.Immutable

/** Several lists that are shown as one, without a copy when a part of it opens or closes. */
@Immutable
class RowList private constructor(private val parts: List<List<NavRow>>) : AbstractList<NavRow>() {
    private val ends = IntArray(parts.size).also { ends ->
        var end = 0
        for (i in parts.indices) {
            end += parts[i].size
            ends[i] = end
        }
    }

    override val size: Int get() = ends.lastOrNull() ?: 0

    override fun get(index: Int): NavRow {
        var start = 0
        for (i in parts.indices) {
            if (index < ends[i]) return parts[i][index - start]
            start = ends[i]
        }
        throw IndexOutOfBoundsException("$index of $size")
    }

    fun indexOfThread(id: Long): Int = indexOfFirst { it is NavRow.Thread && it.id == id }

    companion object {
        private val Nothing = listOf<NavRow>(NavRow.Empty)

        fun of(listing: Listing, snoozedOpen: Boolean, closedOpen: Boolean): RowList {
            val parts = ArrayList<List<NavRow>>(5)
            parts.add(listing.active.ifEmpty { Nothing })
            fun resting(standing: Standing, rows: List<NavRow.Thread>, open: Boolean) {
                if (rows.isEmpty()) return
                parts.add(listOf(NavRow.Disclosure(standing, rows.size, open)))
                if (open) parts.add(rows)
            }
            resting(Standing.Snoozed, listing.snoozed, snoozedOpen)
            resting(Standing.Closed, listing.closed, closedOpen)
            return RowList(parts)
        }

        fun of(rows: List<NavRow>): RowList = RowList(listOf(rows.ifEmpty { Nothing }))
    }
}

/** The first visible row and how far it is scrolled off. */
@Immutable
data class ListPosition(val index: Int, val offset: Int) {
    companion object {
        val Top = ListPosition(0, 0)
    }
}

/** Where somebody was in a list, to find the place again when the list has changed. */
@Immutable
class Anchor(val rows: List<NavRow>, val position: ListPosition) {
    /**
     * The same row if it is still in its section. Otherwise the next one of that section which is, then the nearest one
     * before it, then whatever is at that index. At the very top it stays there, so that what arrives is seen.
     */
    fun find(now: List<NavRow>): ListPosition {
        if (now.isEmpty() || rows.isEmpty() || position == ListPosition.Top) return ListPosition.Top
        if (now === rows) return position
        val at = position.index.coerceIn(0, rows.size - 1)
        // Most changes move a row by a few places or not at all, and a map of a long list takes longer than a frame.
        for (away in 0..NEAR) {
            for (i in if (away == 0) at..at else at - away..at + away step 2 * away) {
                val row = now.getOrNull(i) ?: continue
                if (row.key == rows[at].key && row.group == rows[at].group) return ListPosition(i, position.offset)
            }
        }
        val places = HashMap<Long, Int>(now.size * 2)
        for (i in now.indices) places[now[i].key] = i
        fun placeOf(row: NavRow): Int? = places[row.key]?.takeIf { now[it].group == row.group }

        placeOf(rows[at])?.let { return ListPosition(it, position.offset) }
        val group = rows[at].group
        var i = at + 1
        while (i < rows.size && rows[i].group == group) {
            placeOf(rows[i])?.let { return ListPosition(it, 0) }
            i++
        }
        for (before in at - 1 downTo 0) placeOf(rows[before])?.let { return ListPosition(it, 0) }
        return ListPosition(position.index.coerceIn(0, now.size - 1), 0)
    }

    private companion object {
        const val NEAR = 64
    }
}
