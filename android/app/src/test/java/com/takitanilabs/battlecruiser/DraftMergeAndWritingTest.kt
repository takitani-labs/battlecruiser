package com.takitanilabs.battlecruiser

import com.takitanilabs.battlecruiser.data.DraftMerge
import com.takitanilabs.battlecruiser.data.InlineReply
import com.takitanilabs.battlecruiser.data.OutgoingMessage
import com.takitanilabs.battlecruiser.data.WritingStore
import com.takitanilabs.battlecruiser.proto.CallError
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Draft
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.proto.Prompt
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.proto.Reply
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

@OptIn(ExperimentalCoroutinesApi::class)
class DraftMergeAndWritingTest {
    @get:Rule
    val tmp = TemporaryFolder()

    private fun pic(n: Int) = Picture(id = n.toString().padStart(64, '0'), width = 100, height = 100, bytes = 500)

    @Test
    fun threeWayMergePreservesEditsAndRenumbersImageTags() {
        val p1 = pic(1)
        val p2 = pic(2)
        val p3 = pic(3)

        val was = Prompt("See [Image #1] here", listOf(p1))
        val mine = Prompt("See [Image #1] and [Image #2]", listOf(p1, p2))
        val news = Prompt("Desktop added [Image #2]", listOf(p1, p3))

        val merged = DraftMerge.merge(was, mine, news)
        assertEquals(listOf(p1, p3, p2), merged.pictures)
        // news keeps [Image #2] pointing to p3; mine's [Image #2] (p2) renumbers to [Image #3]
        assertEquals("Desktop added [Image #2]\n\nSee [Image #1] and [Image #3]", merged.text)
    }

    @Test
    fun offlineOutboxPersistsAcrossRestartsAndRecoversOnError() = runTest {
        val storage = File(tmp.root, "writing.json")
        var online = false
        val received = mutableListOf<DaemonCall>()

        val store1 = WritingStore(
            storageFile = storage,
            callDaemon = { call ->
                received.add(call)
                if (!online) CallResult.Disconnected else CallResult.Ok(Reply.Done)
            },
            onChanged = {},
        )
        store1.type(10L, Prompt("Ship Android app"))
        val queued = store1.enqueueSend(10L, 1L)
        assertNotNull(queued)
        assertTrue(store1.draft(10L).mine.isEmpty)
        store1.deliver(queued!!)
        // Offline: stays in outbox and on disk!
        assertEquals(1, store1.waitingSends(10L).size)
        assertTrue(storage.exists())

        // Simulate app restart & reconnect
        online = true
        val store2 = WritingStore(
            storageFile = storage,
            callDaemon = { call ->
                received.add(call)
                CallResult.Ok(Reply.Done)
            },
            onChanged = {},
        )
        val resumed = store2.allQueuedForResume()
        assertEquals(1, resumed.size)
        assertEquals(queued.request, resumed.single().request)
        store2.deliver(resumed.single())
        assertTrue(store2.waitingSends(10L).isEmpty())

        // Failed send restores prompt back to draft with error reason
        val store3 = WritingStore(
            storageFile = File(tmp.root, "writing_err.json"),
            callDaemon = { CallResult.Err(CallError("other_account", "Switched account")) },
            onChanged = {},
        )
        store3.type(20L, Prompt("Keep my words"))
        val failQueued = store3.enqueueSend(20L, 1L)!!
        store3.deliver(failQueued)
        assertEquals("Keep my words", store3.draft(20L).mine.text)
        assertEquals("Switched account", store3.draft(20L).why)
    }

    /** A daemon that keeps the draft of one thread, as `bc-daemon` does, and can lose its connection. */
    private class Desk(var draft: Prompt = Prompt()) {
        val calls = mutableListOf<DaemonCall>()
        var answer: ((DaemonCall) -> CallResult<Reply>?)? = null

        fun sends(): List<DaemonCall.Send> = calls.filterIsInstance<DaemonCall.Send>()

        fun call(call: DaemonCall): CallResult<Reply> {
            calls.add(call)
            answer?.invoke(call)?.let { return it }
            return when (call) {
                is DaemonCall.GetDraft -> CallResult.Ok(Reply.DraftReply(Draft(prompt = draft)))
                is DaemonCall.SaveDraft -> {
                    draft = DraftMerge.merge(call.was, call.prompt.prompt, draft)
                    CallResult.Ok(Reply.DraftReply(Draft(prompt = draft)))
                }
                is DaemonCall.Send -> {
                    draft = DraftMerge.merge(call.was, Prompt(), draft)
                    CallResult.Ok(Reply.Done)
                }
                else -> CallResult.Ok(Reply.Done)
            }
        }
    }

    private fun WritingStore.reply(text: String, account: Long = 3L): OutgoingMessage =
        (enqueueInlineReply(10L, account, text) as InlineReply.Queued).message

    private fun Desk.store(name: String, failed: MutableList<Pair<String, String>> = mutableListOf()) = WritingStore(
        storageFile = File(tmp.root, "$name.json"),
        callDaemon = { call(it) },
        onInlineReply = { reply -> reply.refused?.let { failed.add(reply.prompt.text to it) } },
        onChanged = {},
    )

    @Test
    fun anInlineReplyLeavesEveryDraftAlone() = runTest {
        val drafts = listOf(
            Prompt(),
            Prompt("A saved draft"),
            Prompt("", listOf(pic(1))),
            Prompt("See [Image #1]", listOf(pic(1), pic(2))),
        )
        for ((n, draft) in drafts.withIndex()) {
            val desk = Desk(draft)
            val store = desk.store("kept$n")
            store.loadDraft(10L)
            store.deliver(store.reply("yes, go on"))
            val sent = desk.sends().single()
            assertEquals(Prompt("yes, go on"), sent.prompt)
            assertEquals(Prompt(), sent.was)
            assertEquals(3L, sent.account)
            assertEquals(10L, sent.thread)
            assertEquals(draft, store.draft(10L).mine)
            assertEquals(draft, desk.draft)
            assertTrue(store.allQueuedForResume().isEmpty())
        }
    }

    @Test
    fun anInlineReplyLeavesUnsavedWordsAndEditsElsewhereAlone() = runTest {
        val desk = Desk(Prompt("old"))
        val store = desk.store("unsaved")
        store.loadDraft(10L)
        store.type(10L, Prompt("old and not saved yet", listOf(pic(1))))
        // The reply waits while somebody writes on the computer.
        val reply = store.reply("go on")
        desk.draft = Prompt("written on the desktop")
        store.deliver(reply)
        assertEquals(Prompt("old and not saved yet", listOf(pic(1))), store.draft(10L).mine)
        assertEquals("written on the desktop", desk.draft.text)

        store.onDraftPush(10L, desk.draft)
        assertEquals("written on the desktop\n\nold and not saved yet", store.draft(10L).mine.text)
        store.saveDraft(10L)
        assertEquals("written on the desktop\n\nold and not saved yet", desk.draft.text)
        assertEquals(listOf(pic(1)), desk.draft.pictures)
        assertEquals("go on", desk.sends().single().prompt.text)
    }

    @Test
    fun anInlineReplyDuringASaveOfTheDraft() = runTest {
        val desk = Desk()
        val store = desk.store("saving")
        val saving = CompletableDeferred<Unit>()
        val slow = WritingStore(
            storageFile = null,
            callDaemon = { call ->
                if (call is DaemonCall.SaveDraft) saving.await()
                desk.call(call)
            },
            onChanged = {},
        )
        slow.type(10L, Prompt("half a thought"))
        val job = launch { slow.saveDraft(10L) }
        runCurrent()
        slow.deliver(slow.reply("ok"))
        assertEquals("half a thought", slow.draft(10L).mine.text)
        saving.complete(Unit)
        job.join()
        assertEquals("half a thought", slow.draft(10L).mine.text)
        assertEquals("half a thought", desk.draft.text)
        assertEquals(Prompt("ok"), desk.sends().single().prompt)

        // And a draft is still saved while a reply waits for the connection.
        desk.answer = { if (it is DaemonCall.Send) CallResult.Disconnected else null }
        store.type(10L, Prompt("half a thought more"))
        store.deliver(store.reply("waits"))
        store.saveDraft(10L)
        assertTrue(desk.draft.text.contains("half a thought more"))
    }

    @Test
    fun anInlineReplyWaitsForTheConnectionWithTheSameRequest() = runTest {
        val desk = Desk(Prompt("draft"))
        desk.answer = { CallResult.Disconnected }
        val before = desk.store("offline")
        before.type(10L, Prompt("not saved"))
        val reply = before.reply("  spaces stay  ")
        before.deliver(reply)
        assertEquals("  spaces stay  ", before.waitingSends(10L).single().prompt.text)

        // The app was ended and comes back with the connection.
        desk.answer = null
        val after = desk.store("offline")
        assertEquals("not saved", after.draft(10L).mine.text)
        val waiting = after.allQueuedForResume().single()
        assertTrue(waiting.isInlineReply && waiting.retried)
        after.deliver(waiting)
        after.deliver(waiting)
        assertEquals("one request, however often it is sent", setOf(reply.request), desk.sends().map { it.request }.toSet())
        assertTrue(after.waitingSends(10L).isEmpty())
        assertEquals("not saved", after.draft(10L).mine.text)
        assertEquals("draft", desk.draft.text)
        assertTrue(desk.store("offline").allQueuedForResume().isEmpty())
    }

    @Test
    fun aRefusedInlineReplyIsToldAndNotMerged() = runTest {
        for (error in listOf(CallError("other_account", "Another account"), CallError("gone", "No such thread"))) {
            val desk = Desk()
            desk.answer = { if (it is DaemonCall.Send) CallResult.Err(error) else null }
            val failed = mutableListOf<Pair<String, String>>()
            val store = desk.store("refused_${error.code}", failed)
            store.type(10L, Prompt("my draft", listOf(pic(4))))
            store.deliver(store.reply("yes"))
            assertEquals(listOf("yes" to error.message), failed)
            assertEquals(Prompt("my draft", listOf(pic(4))), store.draft(10L).mine)
            assertEquals("", store.draft(10L).why)
            assertTrue(store.waitingSends(10L).isEmpty())
        }
        // Without the permission for notifications nobody was told, so the words stay, also in the next process.
        val closed = Desk()
        closed.answer = { if (it is DaemonCall.Send) CallResult.Err(CallError("gone", "No such thread")) else null }
        val untold = closed.store("untold")
        untold.deliver(untold.reply("yes, and the tests too"))
        untold.deliver(untold.reply("one more"))
        val next = closed.store("untold")
        assertEquals(
            listOf("yes, and the tests too" to "No such thread", "one more" to "No such thread"),
            next.refusedReplies().map { it.prompt.text to it.refused },
        )
        assertTrue("it is not sent again", next.allQueuedForResume().isEmpty())
        assertTrue("and does not wait", next.waitingSends(10L).isEmpty())
        assertEquals("nor in the draft", Prompt(), next.draft(10L).mine)
        next.told(next.refusedReplies().first())
        assertEquals(listOf("one more"), closed.store("untold").refusedReplies().map { it.prompt.text })
        // A daemon that restarts takes it afterwards.
        val desk = Desk()
        desk.answer = { CallResult.Err(CallError("stopping", "Stopping")) }
        val store = desk.store("stopping")
        store.deliver(store.reply("later"))
        assertEquals(1, store.waitingSends(10L).size)
    }

    @Test
    fun anEmptyOrEndlessInlineReplyIsNotQueued() {
        val store = Desk().store("blank")
        assertEquals(InlineReply.Blank, store.enqueueInlineReply(10L, 3L, " \n "))
        assertEquals(InlineReply.TooLong, store.enqueueInlineReply(10L, 3L, "é".repeat(Protocol.MAX_PROMPT_BYTES / 2 + 1)))
        assertTrue(store.waitingSends(10L).isEmpty())
        assertTrue(store.reply("é".repeat(Protocol.MAX_PROMPT_BYTES / 2)).isInlineReply)
    }

    @Test
    fun aQuickReplyIsTakenAfterAReconnect() = runTest {
        val desk = Desk(Prompt())
        val store = desk.store("reconnect")
        store.loadDraft(10L)
        store.forgetLoaded()
        assertNull(store.enqueueSend(10L, 3L, quickReplyText = "Go ahead"))
        store.loadDraft(10L)
        assertTrue(store.allQueuedForResume().isEmpty())
        assertTrue(store.isLoaded(10L))
        assertEquals(Prompt("Go ahead"), store.enqueueSend(10L, 3L, quickReplyText = "Go ahead")?.prompt)
    }

    @Test
    fun anOutboxOfTheVersionBeforeIsRead() {
        val file = File(tmp.root, "old.json")
        file.writeText(
            """{"drafts":{},"outbox":[{"key":"sent1.a","threadId":10,"request":"a","account":1,"was":{},"prompt":{"text":"hi"}}]}""",
        )
        val store = WritingStore(storageFile = file, callDaemon = { CallResult.Disconnected }, onChanged = {})
        val kept = store.waitingSends(10L).single()
        assertEquals("hi", kept.prompt.text)
        assertEquals(false, kept.isInlineReply)
        assertNull(kept.refused)
    }
}
