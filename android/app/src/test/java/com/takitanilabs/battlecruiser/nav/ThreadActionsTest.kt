package com.takitanilabs.battlecruiser.nav

import com.takitanilabs.battlecruiser.proto.CallError
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Reply
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ThreadActionsTest {
    private val calls = ArrayList<DaemonCall>()
    private val put = ArrayList<Long>()
    private var answer: (DaemonCall) -> CallResult<Reply> = { CallResult.Ok(Reply.Done) }

    private fun TestScope.actions() = ThreadActions(
        scope = backgroundScope,
        title = { "Title $it" },
        call = { call ->
            calls.add(call)
            answer(call)
        },
        put = put::add,
    )

    private fun error(code: String, message: String) = CallResult.Err(CallError(code, message))

    @Test
    fun anIdleThreadClosesWithOneCall() = runTest {
        val actions = actions()
        actions.close(7)
        runCurrent()
        assertEquals(listOf<DaemonCall>(DaemonCall.CloseThread(7, stop = false)), calls)
        assertEquals(listOf(7L), put)
        assertNull(actions.state.value.question)
        assertTrue(actions.state.value.notice!!.text.startsWith("Closed."))
        assertNull("no undo for an ended agent", actions.state.value.notice!!.undo)
    }

    @Test
    fun aWorkingThreadEndsOnlyAfterAYes() = runTest {
        answer = { call ->
            if (call is DaemonCall.CloseThread && !call.stop) error("busy", "The agent works.") else CallResult.Ok(Reply.Done)
        }
        val actions = actions()
        actions.close(7)
        runCurrent()
        assertEquals(CloseQuestion(7, "Title 7", "The agent works."), actions.state.value.question)
        assertNull(actions.state.value.notice)
        val old = actions.state.value.question!!
        actions.keepOpen(old)
        runCurrent()
        assertNull(actions.state.value.question)
        assertEquals(1, calls.size)
        assertTrue(put.isEmpty())

        actions.closeAnyway(old)
        runCurrent()
        assertEquals("nothing to say yes to", 1, calls.size)

        actions.close(7)
        runCurrent()
        actions.closeAnyway(actions.state.value.question!!)
        runCurrent()
        assertEquals(
            listOf<DaemonCall>(
                DaemonCall.CloseThread(7, stop = false), DaemonCall.CloseThread(7, stop = false),
                DaemonCall.CloseThread(7, stop = true),
            ),
            calls,
        )
        assertEquals(listOf(7L), put)
    }

    private val busy: (DaemonCall) -> CallResult<Reply> = { call ->
        if (call is DaemonCall.CloseThread && !call.stop) error("busy", "The agent works.") else CallResult.Ok(Reply.Done)
    }

    @Test
    fun aYesClosesTheThreadThatItWasReadFor() = runTest {
        answer = busy
        val actions = actions()
        actions.close(7)
        runCurrent()
        val seven = actions.state.value.question!!
        actions.close(8)
        runCurrent()
        assertEquals("the second one waits", seven, actions.state.value.question)

        calls.clear()
        actions.closeAnyway(seven)
        actions.closeAnyway(seven)
        runCurrent()
        assertEquals("one yes for one question", listOf<DaemonCall>(DaemonCall.CloseThread(7, stop = true)), calls)
        val eight = actions.state.value.question!!
        assertEquals(8L, eight.thread)
        actions.keepOpen(eight)
        runCurrent()
        assertNull(actions.state.value.question)
        assertEquals(listOf(7L), put)
    }

    @Test
    fun nothingIsAskedOverTheConversationOfANotification() = runTest {
        answer = busy
        val way = CompletableDeferred<Unit>()
        val actions = ThreadActions(backgroundScope, { "Title $it" }, { call ->
            if (call == DaemonCall.CloseThread(8, stop = false)) way.await()
            busy(call)
        })
        actions.close(7)
        actions.close(8)
        runCurrent()
        assertEquals(7L, actions.state.value.question?.thread)
        actions.leave()
        assertNull("the one that was there", actions.state.value.question)
        way.complete(Unit)
        runCurrent()
        assertNull("the one that was on its way", actions.state.value.question)
        assertEquals("\"Title 8\" is still open. The agent works.", actions.state.value.notice?.text)
        assertTrue(actions.state.value.busy.isEmpty())

        actions.close(8)
        runCurrent()
        assertEquals("asked for after that", 8L, actions.state.value.question?.thread)
    }

    @Test
    fun everyFailureHasItsOwnWords() = runTest {
        val actions = actions()
        fun said(result: CallResult<Reply>): String {
            answer = { result }
            actions.snooze(7)
            runCurrent()
            return actions.state.value.notice!!.text
        }
        val words = listOf(
            said(error("denied", "Not for a phone.")),
            said(error("busy", "Something runs.")),
            said(error("unknown_thread", "No such thread.")),
            said(CallResult.Disconnected),
        )
        assertEquals(4, words.toSet().size)
        assertEquals("Battlecruiser on the computer has to be updated before a phone can do this.", words[0])
        assertEquals("Something runs.", words[1])
        assertEquals("No such thread.", words[2])
        assertTrue(words[3].startsWith("The connection broke."))
        assertTrue(put.isEmpty())
        assertNull(actions.state.value.question)

        answer = { error("busy", "It still runs.") }
        actions.close(7)
        runCurrent()
        actions.closeAnyway(actions.state.value.question!!)
        runCurrent()
        assertNull("the same question does not come twice", actions.state.value.question)
        assertEquals("It still runs.", actions.state.value.notice!!.text)
    }

    @Test
    fun undoSendsTheOppositeCall() = runTest {
        val actions = actions()
        actions.snooze(7)
        runCurrent()
        actions.undo(actions.state.value.notice!!)
        runCurrent()
        actions.undo(actions.state.value.notice!!)
        runCurrent()
        assertEquals(
            listOf(DaemonCall.SnoozeThread(7), DaemonCall.UnsnoozeThread(7), DaemonCall.SnoozeThread(7)),
            calls,
        )
    }

    @Test
    fun twoTapsAreOneCall() = runTest {
        val slow = CompletableDeferred<Unit>()
        val actions = ThreadActions(backgroundScope, { "" }, {
            calls.add(it)
            slow.await()
            CallResult.Ok(Reply.Done)
        })
        actions.close(7)
        actions.close(7)
        actions.snooze(7)
        actions.snooze(8)
        runCurrent()
        assertEquals(setOf(7L, 8L), actions.state.value.busy)
        assertEquals(2, calls.size)

        // The answer comes after another computer was chosen, so it says nothing here.
        actions.reset()
        slow.complete(Unit)
        runCurrent()
        assertEquals(ActionState(), actions.state.value)
    }

    /** Whatever page shows it, and however often the page changes. */
    @Test
    fun aNoticeHasOneTimeAndOneTouch() = runTest {
        val actions = actions()
        var felt = 0
        backgroundScope.launch { actions.done.collect { felt++ } }
        runCurrent()
        actions.snooze(7)
        runCurrent()
        advanceTimeBy(5_000)
        assertEquals(7L, actions.state.value.notice?.thread)
        actions.unsnooze(8)
        runCurrent()
        advanceTimeBy(5_000)
        assertEquals("the new one has its own six seconds", 8L, actions.state.value.notice?.thread)
        advanceTimeBy(1_001)
        assertNull(actions.state.value.notice)
        assertEquals(2, felt)

        actions.say("Nobody did this.")
        runCurrent()
        assertEquals(2, felt)
        backgroundScope.launch { actions.done.collect { felt += 100 } }
        runCurrent()
        assertEquals("a page that comes later feels nothing", 2, felt)
    }

    @Test
    fun anOldNoticeDoesNotTakeTheNewOneAway() = runTest {
        val actions = actions()
        actions.say("first")
        val first = actions.state.value.notice!!
        actions.say("second")
        actions.dismiss(first)
        assertEquals("second", actions.state.value.notice?.text)
    }
}
