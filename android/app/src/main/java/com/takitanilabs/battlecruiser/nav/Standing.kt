package com.takitanilabs.battlecruiser.nav

import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState

/** Where a thread belongs. Closed wins when it carries both timestamps. */
enum class Standing { Open, Snoozed, Closed }

val ThreadInfo.standing: Standing
    get() = when {
        closed != null -> Standing.Closed
        snoozed != null -> Standing.Snoozed
        else -> Standing.Open
    }

/** The parts of a list of open threads, in the order they are shown. */
enum class Section(val title: String) {
    NeedsYou("Needs you"),
    ToRead("To read"),
    Working("Working"),
    Rest("Everything else"),
}

/** For an open thread. The first two are also the two tiers that [Attention] goes through. */
val ThreadInfo.section: Section
    get() = when {
        needsYou -> Section.NeedsYou
        state is ThreadState.Working -> Section.Working
        unseen || state is ThreadState.Failed -> Section.ToRead
        state is ThreadState.Background -> Section.Working
        else -> Section.Rest
    }

/** 0 for one that asks, 1 for one with something to read, null for all others. */
val ThreadInfo.attentionTier: Int?
    get() = when {
        !isOpen -> null
        section == Section.NeedsYou -> 0
        section == Section.ToRead -> 1
        else -> null
    }

/** The order people expect of names with numbers in them: `v2` before `v10`. Both come from `Formatter.fold`. */
fun compareNatural(a: String, b: String): Int {
    var i = 0
    var j = 0
    while (true) {
        val x = digitsFrom(a, i)
        val y = digitsFrom(b, j)
        if (x == i || y == j) {
            if (i == a.length || j == b.length) return (a.length - i).compareTo(b.length - j)
            val order = a[i].compareTo(b[j])
            if (order != 0) return order
            i++
            j++
            continue
        }
        val m = a.substring(i, x).trimStart('0')
        val n = b.substring(j, y).trimStart('0')
        var order = m.length.compareTo(n.length)
        if (order == 0) order = m.compareTo(n)
        if (order == 0) order = (x - i).compareTo(y - j)
        if (order != 0) return order
        i = x
        j = y
    }
}

private fun digitsFrom(text: String, from: Int): Int {
    var end = from
    while (end < text.length && text[end] in '0'..'9') end++
    return end
}
