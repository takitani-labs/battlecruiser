package com.takitanilabs.battlecruiser

import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.model.RowsBuilder
import com.takitanilabs.battlecruiser.model.TranscriptEngine
import com.takitanilabs.battlecruiser.model.TranscriptRow
import com.takitanilabs.battlecruiser.proto.Account
import com.takitanilabs.battlecruiser.proto.Append
import com.takitanilabs.battlecruiser.proto.Change
import com.takitanilabs.battlecruiser.proto.Config
import com.takitanilabs.battlecruiser.proto.Content
import com.takitanilabs.battlecruiser.proto.Item
import com.takitanilabs.battlecruiser.proto.Outcome
import com.takitanilabs.battlecruiser.proto.Page
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState
import com.takitanilabs.battlecruiser.proto.Tool
import com.takitanilabs.battlecruiser.proto.Transcript
import com.takitanilabs.battlecruiser.proto.Turn
import com.takitanilabs.battlecruiser.proto.TurnEnd
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TranscriptAndRowsTest {
    private fun textItem(id: Long, turn: Long, text: String, status: String = "running") = Item(
        id = id,
        turn = turn,
        at = 1000L,
        ended = if (status == "running") null else 2000L,
        status = status,
        content = Content.Text(text),
    )

    @Test
    fun appendVerifiesUtf8ByteOffsetsLikeRustBcProto() {
        var t = Transcript()
        t = TranscriptEngine.apply(t, Change(thread = 1, items = listOf(textItem(5, 4, ""))))
        // "olá" is 4 UTF-8 bytes (o=1, l=1, á=2)
        t = TranscriptEngine.append(t, Append(1, 5, 0, "olá"))!!
        t = TranscriptEngine.append(t, Append(1, 5, 4, " mundo"))!!
        assertEquals(Content.Text("olá mundo"), t.page.items.single().content)

        // Wrong byte offset (3 instead of 10) -> out of step (null)
        assertNull(TranscriptEngine.append(t, Append(1, 5, 3, "!")))
        // Unknown item -> out of step (null)
        assertNull(TranscriptEngine.append(t, Append(1, 6, 0, "!")))
    }

    @Test
    fun reopenPreservesOlderLoadedTurns() {
        val before = Transcript(
            page = Page(
                turns = listOf(Turn(1, 1, false, 100, TurnEnd(200, Outcome.Completed)), Turn(10, 1, false, 300)),
                items = listOf(textItem(2, 1, "old", "done"), textItem(11, 10, "new", "done")),
                more = null,
            ),
        )
        val fresh = Transcript(
            page = Page(
                turns = listOf(Turn(10, 1, false, 300, TurnEnd(400, Outcome.Completed))),
                items = listOf(textItem(11, 10, "new updated", "done")),
                more = 10,
            ),
        )
        val merged = TranscriptEngine.reopen(before, fresh)
        assertEquals(listOf(1L, 10L), merged.page.turns.map { it.id })
        assertEquals(listOf(2L, 11L), merged.page.items.map { it.id })
        assertNull(merged.page.more)
    }

    @Test
    fun groupsCallsAndEscapesInvisibleCharactersInApprovals() {
        val accounts = mapOf(1L to Account(1L, "claude", "Claude", "default"))
        val calls = (1..4).map { idx ->
            Item(
                id = 10L + idx,
                turn = 10L,
                at = 1000L + idx * 100,
                ended = 1100L + idx * 100,
                status = if (idx == 3) "failed" else "done",
                content = Content.ToolCall(
                    Tool("Read", "read", "Read file $idx", "src/$idx.rs", if (idx == 3) "missing" else ""),
                ),
            )
        }
        val t = Transcript(
            page = Page(
                turns = listOf(Turn(10L, 1L, false, 1000L, TurnEnd(3500L, Outcome.Completed))),
                items = calls + textItem(20L, 10L, "Done!", "done"),
            ),
        )
        // Turn work folded by default: shows work fold + final answer + footer.
        val folded = RowsBuilder.build(t, accounts, emptySet(), emptyList(), 5000L)
        val workFold = folded.filterIsInstance<TranscriptRow.FoldRow>().first()
        assertEquals("w10", workFold.key)
        assertEquals(1, workFold.failedCount)
        assertTrue(folded.any { it is TranscriptRow.AnswerRow && it.text == "Done!" })

        // Expanding w10 shows grouped call fold g11 + failed call c13 staying visible!
        val expandedWork = RowsBuilder.build(t, accounts, setOf("w10"), emptyList(), 5000L)
        assertTrue(expandedWork.any { it is TranscriptRow.FoldRow && it.key == "g11" && it.label == "Ran 4 calls" })
        assertTrue(expandedWork.any { it is TranscriptRow.CallRow && it.key == "c13" })
        assertFalse(expandedWork.any { it is TranscriptRow.CallRow && it.key == "c11" })

        // Bidi override and control characters are escaped in approval text.
        val sanitized = RowsBuilder.visible("echo ok\u202E\u200B\u0007")
        assertTrue(sanitized.contains("\\u{202e}"))
        assertTrue(sanitized.contains("\\u{200b}"))
        assertTrue(sanitized.contains("\\u{7}"))
    }

    @Test
    fun scalesCleanlyToThousandsOfThreadsAndTenThousandItems() {
        val now = 1_750_000_000_000L
        val threads = (1..2_000).map { i ->
            ThreadInfo(
                id = i.toLong(),
                project = (i % 40).toLong(),
                title = "Thread #$i — configuração rápida",
                config = Config(account = 1L),
                state = when {
                    i == 1500 -> ThreadState.Approval
                    i % 10 == 0 -> ThreadState.Working
                    else -> ThreadState.Idle
                },
                since = now - i * 1000L,
                returned = now - i * 1000L,
                unseen = i % 5 == 0,
                closed = if (i > 1900) now - i else null,
            )
        }
        val t0 = System.nanoTime()
        val sorted = threads.sortedWith(Formatter.threadOrder)
        val q = Formatter.fold("configuracao rapida 1500")
        val hits = sorted.filter { Formatter.matches(q, Formatter.fold(it.title)) }
        val elapsedMs = (System.nanoTime() - t0) / 1_000_000L

        assertEquals(1500L, sorted.first().id) // Needs approval sorts first
        assertEquals(1, hits.size)
        assertEquals(1500L, hits.single().id)
        assertEquals(MarkKind.Approval, Formatter.badge(sorted.first(), now).mark)
        assertTrue("Expected fast sort+filter on 2,000 threads, took ${elapsedMs}ms", elapsedMs < 250L)

        // 10,000 items transcript projection budget
        val items = (1..10_000).map { idx ->
            textItem(id = idx.toLong(), turn = 1L, text = "Message $idx", status = "done")
        }
        val big = Transcript(
            page = Page(
                turns = listOf(Turn(1L, 1L, false, now - 10_000L, TurnEnd(now, Outcome.Completed))),
                items = items,
            ),
        )
        val t1 = System.nanoTime()
        val rows = RowsBuilder.build(big, mapOf(1L to Account(1L, "claude", "Claude", "default")), setOf("w1"), emptyList(), now)
        val projMs = (System.nanoTime() - t1) / 1_000_000L
        assertNotNull(rows)
        assertTrue(rows.size >= 10_000)
        assertTrue("Expected fast 10k row projection, took ${projMs}ms", projMs < 500L)
    }
}
