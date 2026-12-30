package com.takitanilabs.battlecruiser.model

import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.data.OutgoingMessage
import com.takitanilabs.battlecruiser.proto.Account
import com.takitanilabs.battlecruiser.proto.Activity
import com.takitanilabs.battlecruiser.proto.Ask
import com.takitanilabs.battlecruiser.proto.Content
import com.takitanilabs.battlecruiser.proto.Failure
import com.takitanilabs.battlecruiser.proto.Item
import com.takitanilabs.battlecruiser.proto.Look
import com.takitanilabs.battlecruiser.proto.Notice
import com.takitanilabs.battlecruiser.proto.Outcome
import com.takitanilabs.battlecruiser.proto.Part
import com.takitanilabs.battlecruiser.proto.PartFormat
import com.takitanilabs.battlecruiser.proto.Prompt
import com.takitanilabs.battlecruiser.proto.Transcript
import com.takitanilabs.battlecruiser.proto.Turn
import kotlin.math.ceil

@Immutable
data class StatusBanner(
    val text: String,
    val detail: String,
    val canStop: Boolean,
    val mark: MarkKind,
)

@Immutable
sealed interface TranscriptRow {
    val key: String
    val contentType: String

    @Immutable
    data class MessageRow(
        override val key: String,
        val prompt: Prompt,
        val pendingState: String? = null,
        val request: String? = null,
        val expanded: Boolean = false,
    ) : TranscriptRow {
        override val contentType: String = "message"
    }

    @Immutable
    data class AnswerRow(
        override val key: String,
        val itemId: Long,
        val text: String,
        val isThinking: Boolean,
        val isRunning: Boolean,
        val expanded: Boolean,
    ) : TranscriptRow {
        override val contentType: String = if (isThinking) "thinking" else "answer"
    }

    @Immutable
    data class FoldRow(
        override val key: String,
        val label: String,
        val detail: String,
        val failedCount: Int,
        val open: Boolean,
    ) : TranscriptRow {
        override val contentType: String = "fold"
    }

    @Immutable
    data class CallRow(
        override val key: String,
        val item: Item,
        val open: Boolean,
        val time: String?,
        val pictureCount: Int,
    ) : TranscriptRow {
        override val contentType: String = "call"
    }

    @Immutable
    data class FooterRow(
        override val key: String,
        val at: Long,
        val accountLabel: String?,
    ) : TranscriptRow {
        override val contentType: String = "footer"
    }

    @Immutable
    data class DividerRow(
        override val key: String,
        val text: String,
    ) : TranscriptRow {
        override val contentType: String = "divider"
    }

    @Immutable
    data class SaidRow(
        override val key: String,
        val text: String,
        val warning: Boolean,
    ) : TranscriptRow {
        override val contentType: String = "said"
    }

    @Immutable
    data class FailureRow(
        override val key: String,
        val title: String,
        val text: String,
        val detail: String?,
        val mark: MarkKind,
    ) : TranscriptRow {
        override val contentType: String = "failure"
    }
}

/**
 * Projects a [Transcript] into virtualizable [TranscriptRow]s, matching `crates/bc-daemon/src/phone/page/rows.js`.
 */
object RowsBuilder {
    private val TOOL_WORDS = linkedMapOf(
        "command" to "command",
        "read" to "file",
        "edit" to "edit",
        "search" to "search",
        "fetch" to "page",
        "agent" to "agent",
        "other" to "other call",
    )

    private fun isCall(item: Item): Boolean =
        item.content is Content.ToolCall && item.content.tool.kind != "question"

    private fun isEmptyText(item: Item): Boolean = when (val c = item.content) {
        is Content.Text -> c.text.trim().isEmpty()
        is Content.Thinking -> c.text.trim().isEmpty()
        else -> false
    }

    private fun failures(items: List<Item>): Int =
        items.count { it.content is Content.ToolCall && it.status == "failed" }

    fun picturesOf(item: Item): List<Look> = item.parts.mapNotNull { it.picture }

    fun unknownLabel(name: String): String =
        "Not shown on the phone: ${name.replace('_', ' ')}"

    fun build(
        transcript: Transcript,
        accounts: Map<Long, Account>,
        openKeys: Set<String>,
        waitingLocal: List<OutgoingMessage>,
        now: Long,
    ): List<TranscriptRow> {
        val out = ArrayList<TranscriptRow>(transcript.page.items.size + 8)
        val accountName = Formatter.accountNames(accounts)
        val showAccountInFooter = accounts.size > 1

        fun infoOf(accountId: Long?): Pair<String, String> {
            if (accountId == null) return "The agent" to "The agent"
            val name = accountName(accountId).ifBlank { "Unknown account" }
            val agent = Formatter.agentName(accounts, accountId)
            return name to agent
        }

        val items = ArrayDeque(transcript.page.items)
        fun takeUntil(predicate: (Item) -> Boolean): List<Item> {
            val taken = ArrayList<Item>()
            while (items.isNotEmpty() && !predicate(items.first())) {
                taken.add(items.removeFirst())
            }
            return taken
        }

        fun addSingle(item: Item) {
            when (val c = item.content) {
                is Content.User -> {
                    val key = "m${item.id}"
                    out.add(TranscriptRow.MessageRow(key, c.prompt, expanded = key in openKeys))
                }
                is Content.ToolCall -> {
                    val key = "c${item.id}"
                    val open = key in openKeys
                    val time = Formatter.callTime(item.at, item.ended, now, item.status == "running" && !open)
                    out.add(
                        TranscriptRow.CallRow(
                            key = key,
                            item = item,
                            open = open,
                            time = time,
                            pictureCount = picturesOf(item).size,
                        ),
                    )
                }
                is Content.NoticeItem -> when (val n = c.notice) {
                    is Notice.Said -> out.add(TranscriptRow.SaidRow("n${item.id}", n.text, n.warning))
                    is Notice.Switched -> out.add(
                        TranscriptRow.DividerRow(
                            "n${item.id}",
                            "Switched from ${infoOf(n.from).first} to ${infoOf(n.to).first}",
                        ),
                    )
                    is Notice.Compacted -> {
                        val from = n.before?.let { Formatter.tokens(it) }
                        val to = n.after?.let { Formatter.tokens(it) }
                        val sizes = when {
                            from != null && to != null -> "$from to $to"
                            from != null -> "from $from"
                            to != null -> "to $to"
                            else -> ""
                        }
                        val text = if (sizes.isNotEmpty()) "Conversation compacted, $sizes tokens" else "Conversation compacted"
                        out.add(TranscriptRow.DividerRow("n${item.id}", text))
                    }
                    is Notice.Unknown -> out.add(TranscriptRow.DividerRow("n${item.id}", unknownLabel(n.name)))
                }
                is Content.Unknown -> out.add(TranscriptRow.DividerRow("n${item.id}", unknownLabel(c.name)))
                is Content.Text -> {
                    if (c.text.trim().isNotEmpty()) {
                        val key = "a${item.id}"
                        out.add(
                            TranscriptRow.AnswerRow(
                                key = key,
                                itemId = item.id,
                                text = c.text,
                                isThinking = false,
                                isRunning = item.status == "running",
                                expanded = key in openKeys,
                            ),
                        )
                    }
                }
                is Content.Thinking -> {
                    if (c.text.trim().isNotEmpty()) {
                        val foldKey = "t${item.id}"
                        val detail = c.text.take(512).lineSequence().firstOrNull().orEmpty().trim('*')
                        val open = foldKey in openKeys
                        out.add(TranscriptRow.FoldRow(foldKey, "Thinking", detail, 0, open))
                        if (open) {
                            val ansKey = "a${item.id}"
                            out.add(
                                TranscriptRow.AnswerRow(
                                    key = ansKey,
                                    itemId = item.id,
                                    text = c.text,
                                    isThinking = true,
                                    isRunning = item.status == "running",
                                    expanded = ansKey in openKeys,
                                ),
                            )
                        }
                    }
                }
            }
        }

        var lastTurn: Turn? = null
        var lastOwn: List<Item> = emptyList()

        for (turn in transcript.page.turns) {
            val gap = takeUntil { it.id >= turn.id }
            for (item in gap) addSingle(item)

            val prev = lastTurn
            val goesOn = prev != null &&
                prev.byAgent &&
                prev.end?.outcome is Outcome.Completed &&
                turn.at > 0L &&
                prev.end.at > 0L &&
                turn.at - prev.end.at < 60_000L &&
                (lastOwn + gap).none { it.content is Content.User }

            val own = takeUntil { it.turn != turn.id }
            lastTurn = turn
            lastOwn = own

            val (accName, agent) = infoOf(turn.account)
            val nonEmpty = own.filterNot { isEmptyText(it) }.toMutableList()
            val end = turn.end
            if (end?.outcome is Outcome.Stopped && nonEmpty.isEmpty()) continue

            if (turn.byAgent) {
                if (!goesOn) {
                    out.add(TranscriptRow.DividerRow("b${turn.id}", "$agent went on by itself"))
                }
            } else {
                var before = 0
                var hasUser = false
                for (it in nonEmpty) {
                    if (it.content is Content.User) hasUser = true
                    else if (it.content !is Content.NoticeItem) break
                    before++
                }
                if (hasUser) {
                    val head = nonEmpty.subList(0, before).toList()
                    nonEmpty.subList(0, before).clear()
                    for (it in head) addSingle(it)
                }
            }

            val answers = nonEmpty.filter { it.content is Content.Text }
            val finalAnswer = answers.lastOrNull()
            val elapsed = if (end != null && end.at > 0L && turn.at > 0L) end.at - turn.at else null
            var folded = false

            if (end != null) {
                val completed = end.outcome is Outcome.Completed
                val calls = nonEmpty.filter { it.content is Content.ToolCall }
                val hasWork = answers.size > 1 ||
                    (nonEmpty.any { it.content is Content.Thinking } && !(completed && finalAnswer != null)) ||
                    calls.any { completed || (isCall(it) && it.status != "running") }

                val verb = when (end.outcome) {
                    Outcome.Completed -> "Worked for"
                    Outcome.Stopped -> "Stopped after"
                    is Outcome.Failed -> "Failed after"
                    is Outcome.Unknown -> "Ended after"
                }
                val label = if (elapsed == null) verb.substringBefore(' ') else "$verb ${Formatter.took(elapsed)}"
                val seenPics = calls.sumOf { picturesOf(it).size }
                val detail = buildList {
                    if (calls.isNotEmpty()) add(Formatter.counted(calls.size, "call"))
                    if (seenPics > 0) add(Formatter.counted(seenPics, "picture"))
                }.joinToString(", ")

                if (hasWork) {
                    val foldKey = "w${turn.id}"
                    val open = foldKey in openKeys
                    out.add(TranscriptRow.FoldRow(foldKey, label, detail, failures(nonEmpty), open))
                    folded = !open
                } else if (end.outcome is Outcome.Stopped) {
                    out.add(TranscriptRow.SaidRow("w${turn.id}", label, warning = false))
                }
            }

            var i = 0
            while (i < nonEmpty.size) {
                val item = nonEmpty[i]
                var to = i + 1
                if (isCall(item)) {
                    while (to < nonEmpty.size && isCall(nonEmpty[to])) to++
                }
                if (!isCall(item)) {
                    val isProse = item.content is Content.Text || item.content is Content.Thinking
                    if (!folded || item === finalAnswer || !isProse) {
                        addSingle(item)
                    }
                    i = to
                    continue
                }
                val group = nonEmpty.subList(i, to)
                val many = !folded && group.size > 2 && (end != null || to < nonEmpty.size)
                var closedGroup = false
                if (many) {
                    val foldKey = "g${item.id}"
                    val open = foldKey in openKeys
                    out.add(
                        TranscriptRow.FoldRow(
                            key = foldKey,
                            label = "Ran ${Formatter.count(group.size)} calls",
                            detail = summarizeGroup(group),
                            failedCount = failures(group),
                            open = open,
                        ),
                    )
                    closedGroup = !open
                }
                for (call in group) {
                    val shown = !folded && (!closedGroup || call.status == "failed")
                    val toolKind = (call.content as? Content.ToolCall)?.tool?.kind
                    if (shown || (call.status == "running" && (end != null || toolKind == "agent"))) {
                        addSingle(call)
                    }
                }
                i = to
            }

            if (end != null) {
                if (finalAnswer != null || (end.outcome !is Outcome.Failed && (end.at > 0L || turn.account != null))) {
                    val footerAccount = if (showAccountInFooter && turn.account != null) accName else null
                    val timeText = Formatter.clock(end.at, now)
                    if (timeText.isNotEmpty() || footerAccount != null) {
                        out.add(TranscriptRow.FooterRow("e${turn.id}", end.at, footerAccount))
                    }
                }
                val failed = (end.outcome as? Outcome.Failed)?.failure
                if (failed != null) {
                    val other = transcript.live.sessions.firstOrNull { id ->
                        id != turn.account && Formatter.agentName(accounts, id) == agent
                    }
                    val had = other?.let { infoOf(it).first } ?: "Another account"
                    val told = own.any { it.content !is Content.NoticeItem }
                    val (title, text, detail) = describeFailure(failed, accName, agent, had, elapsed, told, now)
                    out.add(
                        TranscriptRow.FailureRow(
                            key = "f${turn.id}",
                            title = title,
                            text = text,
                            detail = detail,
                            mark = if (failed is Failure.Limit) MarkKind.Limit else MarkKind.Failed,
                        ),
                    )
                }
            }
        }

        while (items.isNotEmpty()) addSingle(items.removeFirst())

        val seenRequests = HashSet<String>()
        for (p in transcript.live.pending) {
            seenRequests.add(p.request)
            out.add(
                TranscriptRow.MessageRow(
                    key = "p${p.request}",
                    prompt = p.prompt,
                    pendingState = p.state,
                    request = p.request,
                    expanded = true,
                ),
            )
        }
        for (local in waitingLocal) {
            if (local.request !in seenRequests) {
                out.add(
                    TranscriptRow.MessageRow(
                        key = "p${local.request}",
                        prompt = local.prompt,
                        pendingState = "here",
                        request = local.request,
                        expanded = true,
                    ),
                )
            }
        }

        return out
    }

    /**
     * Prevents newly-closed groups (`g...` / `w...`) from collapsing under the reader's eyes.
     */
    fun protect(
        beforeKeys: Set<String>,
        rows: List<TranscriptRow>,
        openKeys: MutableSet<String>,
        following: Boolean,
    ): Boolean {
        if (beforeKeys.isEmpty()) return false
        if (following && beforeKeys.none { it.startsWith("c") && it in openKeys }) return false
        val first = beforeKeys
            .filterNot { it.startsWith("p") }
            .mapNotNull { it.drop(1).toLongOrNull() }
            .minOrNull() ?: return false
        var added = false
        for (row in rows) {
            if ((row.key.startsWith("g") || row.key.startsWith("w")) && row.key !in beforeKeys) {
                val id = row.key.drop(1).toLongOrNull() ?: continue
                if (id >= first) {
                    openKeys.add(row.key)
                    added = true
                }
            }
        }
        return added
    }

    fun statusBanner(transcript: Transcript, agent: String, now: Long): StatusBanner? {
        val live = transcript.live
        return when (val act = live.activity) {
            is Activity.Stopping -> StatusBanner("Stopping", "", canStop = false, MarkKind.Working)
            else -> when {
                live.asks.isNotEmpty() -> {
                    val isApproval = live.asks.first().ask is Ask.Approval
                    StatusBanner(
                        text = "$agent is waiting for your ${if (isApproval) "approval" else "answer"}",
                        detail = "",
                        canStop = true,
                        mark = if (isApproval) MarkKind.Approval else MarkKind.Question,
                    )
                }
                act is Activity.Retrying -> {
                    val whenText = if (act.at > now) "in ${ceil((act.at - now) / 1000.0).toLong()}s" else "now"
                    val ofPart = if (act.of > 0) ", try ${act.attempt} of ${act.of}" else ""
                    val reason = act.why.trim().trimEnd('.')
                    val reasonPart = if (reason.isNotEmpty()) ": $reason" else ""
                    StatusBanner("Retrying $whenText$ofPart$reasonPart.", "", canStop = true, MarkKind.Working)
                }
                act is Activity.Compacting -> StatusBanner("Compacting the conversation", "", canStop = true, MarkKind.Working)
                act is Activity.Starting -> StatusBanner("$agent is starting", "", canStop = true, MarkKind.Working)
                else -> {
                    val turn = transcript.page.turns.lastOrNull()
                    if (turn != null && turn.end == null) {
                        val waits = if (live.pending.any { it.state == "waiting" }) {
                            "$agent reads your message at its next step"
                        } else {
                            ""
                        }
                        val runningCall = transcript.page.items.lastOrNull {
                            it.id > turn.id && it.status == "running" && it.content is Content.ToolCall
                        }
                        val callLabel = (runningCall?.content as? Content.ToolCall)?.tool?.label.orEmpty()
                        StatusBanner(
                            text = "Working for ${Formatter.running(now - turn.at)}",
                            detail = waits.ifEmpty { callLabel },
                            canStop = true,
                            mark = MarkKind.Working,
                        )
                    } else if (live.background.isNotEmpty()) {
                        StatusBanner(
                            text = "${Formatter.count(live.background.size)} running in the background: ${live.background.joinToString(", ")}",
                            detail = "",
                            canStop = false,
                            mark = MarkKind.Background,
                        )
                    } else {
                        null
                    }
                }
            }
        }
    }

    fun described(look: Look): String {
        val fileName = look.file?.substringAfterLast('/')?.takeIf { it.isNotBlank() }
        val name = if (fileName != null) "Picture $fileName" else "Picture"
        val pic = look.picture ?: return "$name: ${look.error ?: "unavailable"}"
        val dims = if (pic.width > 0 && pic.height > 0) ", ${pic.width} x ${pic.height}" else ""
        return "$name$dims, ${Formatter.bytes(pic.bytes)}"
    }

    fun hint(part: Part): String? {
        if (part.total > part.bytes) {
            val cut = if (part.before > 0L) {
                "Cut here: ${Formatter.bytes(part.before)} came before this."
            } else {
                "Cut here: ${Formatter.bytes(part.bytes)} of ${Formatter.bytes(part.total)} are kept."
            }
            return if (!part.file.isNullOrBlank()) "$cut The whole text is in ${part.file}." else cut
        }
        return if (part.format is PartFormat.Output && !part.file.isNullOrBlank()) {
            "Its output is in ${part.file}."
        } else {
            null
        }
    }

    /**
     * Escapes invisible, control, and bidi-override characters so approvals always read as they actually run.
     */
    fun visible(text: String): String {
        val sb = StringBuilder(text.length)
        var i = 0
        while (i < text.length) {
            val cp = text.codePointAt(i)
            val charCount = Character.charCount(cp)
            if (isHiddenCodePoint(cp)) {
                sb.append("\\u{").append(cp.toString(16)).append('}')
            } else {
                sb.appendCodePoint(cp)
            }
            i += charCount
        }
        return sb.toString()
    }

    private fun isHiddenCodePoint(cp: Int): Boolean {
        if (cp == 0x20 || cp == 0x0A || cp == 0x09 || cp == 0xFE0F) return false
        if (cp in 0x00..0x1F || cp in 0x7F..0x9F) return true
        if (cp == 0x2800 || cp in 0xFFF0..0xFFFB) return true
        if (cp in 0x202A..0x202E || cp in 0x2066..0x2069) return true
        if (cp in 0x200B..0x200F || cp == 0xFEFF || cp == 0x00AD || cp == 0x061C) return true
        val type = Character.getType(cp)
        return type == Character.FORMAT.toInt() ||
            type == Character.CONTROL.toInt() ||
            type == Character.SPACE_SEPARATOR.toInt() ||
            type == Character.LINE_SEPARATOR.toInt() ||
            type == Character.PARAGRAPH_SEPARATOR.toInt()
    }

    /**
     * Slices at most [lines] lines from the start (or [tail] end), returning `(slice, remainderLabel)`.
     */
    fun piece(text: String, lines: Int, tail: Boolean = false): Pair<String, String> {
        if (lines == Int.MAX_VALUE) return text to ""
        val most = (lines.toLong() * 200L).coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
        var part = when {
            text.length <= most -> text
            tail -> text.substring(text.length - most)
            else -> text.substring(0, most)
        }
        var at = if (tail) part.length - if (part.endsWith('\n')) 1 else 0 else -1
        var remaining = lines
        while (remaining > 0) {
            at = if (tail) {
                if (at <= 0) -1 else part.lastIndexOf('\n', at - 1)
            } else {
                part.indexOf('\n', at + 1)
            }
            if (at < 0) break
            remaining--
        }
        if (at >= 0) {
            part = if (tail) part.substring(at + 1) else part.substring(0, at)
        }
        val left = text.length - part.length
        if (left <= 1) return text to ""
        val rest = if (tail) text.substring(0, left) else text.substring(text.length - left)
        val moreLines = rest.count { it == '\n' }
        val label = if (moreLines > 1) Formatter.counted(moreLines, "line") else "${Formatter.count(left)} characters"
        return part to label
    }

    private fun summarizeGroup(group: List<Item>): String {
        val seenPics = group.sumOf { picturesOf(it).size }
        val counts = LinkedHashMap<String, Int>()
        for (item in group) {
            val tool = (item.content as? Content.ToolCall)?.tool ?: continue
            if (tool.kind == "read" && picturesOf(item).isNotEmpty()) continue
            val key = if (tool.kind in TOOL_WORDS) tool.kind else "other"
            counts[key] = (counts[key] ?: 0) + 1
        }
        val parts = ArrayList<String>()
        for ((kind, word) in TOOL_WORDS) {
            val n = counts[kind] ?: continue
            val plural = Formatter.counted(n, word).replace("searchs", "searches")
            parts.add(if (kind == "read") "$plural read" else plural)
        }
        if (seenPics > 0) parts.add(Formatter.counted(seenPics, "picture"))
        return parts.joinToString(", ")
    }

    private fun describeFailure(
        failure: Failure,
        name: String,
        agent: String,
        had: String,
        elapsed: Long?,
        told: Boolean,
        now: Long,
    ): Triple<String, String, String?> = when (failure) {
        is Failure.NoProgram -> Triple(
            "$agent was not found",
            "There is nothing to run at ${failure.path}. Install $agent, then send your message again.",
            null,
        )
        is Failure.NoFolder -> Triple(
            "The folder ${failure.path} is gone",
            "You can read this thread. Put the folder back to go on.",
            null,
        )
        is Failure.SignedOut -> Triple(
            "$name is not signed in",
            if (told) {
                "Run this in a terminal, then send Continue. $agent has your message already."
            } else {
                "If you are online, run this in a terminal, then send your message again."
            },
            failure.command.takeIf { it.isNotBlank() },
        )
        is Failure.Limit -> {
            val text = when {
                failure.until != null && failure.until > now ->
                    "It resets at ${Formatter.clock(failure.until, now)}, in ${Formatter.took(failure.until - now)}."
                failure.until != null ->
                    "It reset at ${Formatter.clock(failure.until, now)}."
                else -> "$agent did not say when it resets."
            }
            Triple("$name reached its ${failure.name}", text, null)
        }
        Failure.SessionLost -> Triple(
            "$agent no longer has this conversation",
            "Your next message starts a new one. It does not know what is above.",
            null,
        )
        Failure.NoSession -> Triple(
            "$name can't open this conversation",
            "$had had this conversation last. Choose that one to go on, or start a new thread.",
            null,
        )
        is Failure.Exited -> {
            if (failure.code == null && failure.signal == null) {
                Triple("$agent could not be started", failure.error, null)
            } else {
                val (titlePart, endPart) = if (failure.code == null) {
                    "was killed" to "got signal ${failure.signal}"
                } else {
                    "stopped unexpectedly" to "ended with code ${failure.code}"
                }
                val after = if (elapsed == null) "" else " after ${Formatter.took(elapsed)}"
                Triple(
                    "$agent $titlePart",
                    "The process $endPart$after. Your next message starts it again.",
                    failure.error.takeIf { it.isNotBlank() },
                )
            }
        }
        Failure.DaemonStopped -> Triple(
            "The daemon stopped while $agent was working",
            "Your next message continues the conversation.",
            null,
        )
        is Failure.Agent -> Triple(
            "$agent reported an error",
            failure.message,
            null,
        )
        is Failure.Unknown -> Triple("The turn failed", "", null)
    }
}
