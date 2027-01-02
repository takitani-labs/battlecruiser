package com.takitanilabs.battlecruiser.model

import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.proto.Account
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState
import java.text.Normalizer
import java.text.NumberFormat
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale
import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.max

enum class MarkKind {
    None,
    Approval,
    Question,
    Working,
    Background,
    Done,
    Limit,
    Failed,
    Snoozed,
    Closed,
}

@Immutable
data class ThreadBadge(
    val word: String,
    val mark: MarkKind,
    val time: String,
    val bold: Boolean,
)

/**
 * Exact formatting rules matching `crates/bc-daemon/src/phone/page/format.js` and `model.js`.
 */
object Formatter {
    private const val DAY_MS = 86_400_000L
    private val COMBINING_MARKS = Regex("""\p{Mn}+""")
    private val WHITESPACE = Regex("""\s+""")

    fun took(ms: Long): String {
        val clamped = max(0L, ms)
        if (clamped > 9_949L) return running(clamped)
        val tenths = (clamped + 50L) / 100L
        return "${tenths / 10}.${tenths % 10}s"
    }

    fun running(ms: Long): String {
        val s = max(0L, ms) / 1000L
        return when {
            s < 60L -> "${s}s"
            s < 3600L -> "${s / 60L}m ${s % 60L}s"
            s < 86_400L -> "${s / 3600L}h ${(s / 60L) % 60L}m"
            else -> "${s / 86_400L}d ${(s / 3600L) % 24L}h"
        }
    }

    fun age(ms: Long): String {
        val m = max(0L, ms) / 60_000L
        return when {
            m < 1L -> "now"
            m < 60L -> "${m}m"
            m < 1440L -> "${m / 60L}h"
            else -> "${m / 1440L}d"
        }
    }

    fun clock(at: Long, now: Long): String {
        if (at == 0L) return ""
        val calAt = Calendar.getInstance().apply { timeInMillis = at }
        val calNow = Calendar.getInstance().apply { timeInMillis = now }
        val midnightAt = Calendar.getInstance().apply {
            clear()
            set(calAt.get(Calendar.YEAR), calAt.get(Calendar.MONTH), calAt.get(Calendar.DAY_OF_MONTH))
        }.timeInMillis
        val midnightNow = Calendar.getInstance().apply {
            clear()
            set(calNow.get(Calendar.YEAR), calNow.get(Calendar.MONTH), calNow.get(Calendar.DAY_OF_MONTH))
        }.timeInMillis
        val days = abs(midnightAt - midnightNow) / DAY_MS
        val date = Date(at)
        val hhmm = SimpleDateFormat("HH:mm", Locale.US).format(date)
        return when {
            days < 1L -> hhmm
            days < 7L -> "${SimpleDateFormat("EEE", Locale.US).format(date)} $hhmm"
            else -> "${calAt.get(Calendar.DAY_OF_MONTH)} ${SimpleDateFormat("MMM", Locale.US).format(date)} $hhmm"
        }
    }

    fun count(n: Long): String = NumberFormat.getIntegerInstance(Locale.US).format(n)
    fun count(n: Int): String = count(n.toLong())

    fun counted(n: Int, singular: String): String = "${count(n)} $singular${if (n == 1) "" else "s"}"
    fun counted(n: Long, singular: String): String = "${count(n)} $singular${if (n == 1L) "" else "s"}"

    private fun tenth(n: Double): String {
        val adjusted = if (abs(n % 1.0 - 0.25) < 1e-9) n - 0.05 else n
        return String.format(Locale.US, "%.1f", adjusted)
    }

    fun tokens(n: Long): String = when {
        n < 1000L -> n.toString()
        n < 999_500L -> "${(n + 500L) / 1000L}k"
        else -> "${tenth(n / 1_000_000.0)}M"
    }

    fun bytes(n: Long): String = when {
        n < 1024L -> counted(n, "byte")
        n < 1_048_064L -> "${(n + 512L) / 1024L} KB"
        else -> "${tenth(n / 1_048_576.0)} MB"
    }

    fun callTime(at: Long, ended: Long?, now: Long, active: Boolean): String? {
        if (at == 0L || ended == 0L) return null
        if (active) return running(now - at)
        return if (ended != null && ended - at >= 1000L) took(ended - at) else null
    }

    fun fold(text: String): String {
        val lower = text.lowercase(Locale.ROOT)
        val decomposed = Normalizer.normalize(lower, Normalizer.Form.NFD)
        val stripped = COMBINING_MARKS.replace(decomposed, "")
        val sb = StringBuilder(stripped.length)
        for (c in stripped) {
            sb.append(
                when (c) {
                    'đ' -> 'd'
                    'ø' -> 'o'
                    'ł' -> 'l'
                    'ı' -> 'i'
                    else -> c
                },
            )
        }
        return sb.toString()
    }

    fun matches(foldedQuery: String, foldedTarget: String): Boolean {
        if (foldedQuery.isBlank()) return true
        return foldedQuery.trim().split(WHITESPACE).all { word -> foldedTarget.contains(word) }
    }

    /**
     * `Thread::order` of `bc-proto`: open before snoozed before closed, in the last two the latest first, then those that
     * need the person, then latest `returned`, then highest `id`.
     */
    val threadOrder: Comparator<ThreadInfo> = Comparator { a, b ->
        val bucket = bucket(a).compareTo(bucket(b))
        if (bucket != 0) return@Comparator bucket
        val tucked = (b.closed ?: b.snoozed ?: 0L).compareTo(a.closed ?: a.snoozed ?: 0L)
        if (tucked != 0) return@Comparator tucked
        if (a.needsYou != b.needsYou) return@Comparator if (a.needsYou) -1 else 1
        val ret = b.returned.compareTo(a.returned)
        if (ret != 0) return@Comparator ret
        b.id.compareTo(a.id)
    }

    private fun bucket(thread: ThreadInfo): Int = when {
        thread.closed != null -> 2
        thread.snoozed != null -> 1
        else -> 0
    }

    fun badge(thread: ThreadInfo, now: Long): ThreadBadge {
        if (thread.closed != null) {
            return ThreadBadge("Closed", MarkKind.Closed, age(now - thread.closed), bold = false)
        }
        if (thread.snoozed != null) {
            return ThreadBadge("Snoozed", MarkKind.Snoozed, age(now - thread.snoozed), bold = false)
        }
        val state = thread.state
        val bold = thread.unseen && (state is ThreadState.Failed || state is ThreadState.Background || state is ThreadState.Idle)
        fun say(word: String, mark: MarkKind, time: String = age(now - if (state is ThreadState.Idle) thread.returned else thread.since)): ThreadBadge =
            ThreadBadge(word, mark, time, bold)

        return when (state) {
            ThreadState.Idle -> if (thread.unseen) say("Done", MarkKind.Done) else say("", MarkKind.None)
            ThreadState.Approval -> say("Approval", MarkKind.Approval)
            ThreadState.Question -> say("Question", MarkKind.Question)
            ThreadState.Working -> say("Working", MarkKind.Working)
            ThreadState.Background -> say("Background", MarkKind.Background)
            ThreadState.Failed -> say("Failed", MarkKind.Failed)
            is ThreadState.Limited -> {
                val until = state.until
                if (until != null && until <= now) {
                    ThreadBadge("", MarkKind.None, "Limit over", bold = false)
                } else {
                    say("Limit", MarkKind.Limit, if (until == null) "" else clock(until, now))
                }
            }
            is ThreadState.Unknown -> say(
                state.name.replaceFirstChar { it.uppercaseChar() },
                MarkKind.None,
            )
        }
    }

    fun accountNames(accounts: Map<Long, Account>): (Long) -> String {
        val distinctAgents = accounts.values.mapTo(HashSet()) { it.agent }
        val several = distinctAgents.size > 1
        return { id ->
            val a = accounts[id]
            val name = a?.name.orEmpty()
            val agent = a?.agent.orEmpty()
            when {
                name == "default" && agent.isNotEmpty() -> agent
                several && name.isNotEmpty() && agent.isNotEmpty() -> "$agent $name"
                name.isNotEmpty() -> name
                agent.isNotEmpty() -> agent
                else -> ""
            }
        }
    }

    fun agentName(accounts: Map<Long, Account>, accountId: Long?): String =
        accountId?.let { accounts[it]?.agent }?.takeIf { it.isNotBlank() } ?: "The agent"
}
