package com.takitanilabs.battlecruiser.data

import com.takitanilabs.battlecruiser.proto.CallError
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Reply
import com.takitanilabs.battlecruiser.proto.SavedLink
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

@OptIn(ExperimentalCoroutinesApi::class)
class LinkQueueTest {
    @get:Rule
    val tmp = TemporaryFolder()

    private val file get() = File(tmp.root, "link_queue_desk.json")

    /** What the next start of the app finds. */
    private fun queue() = LinkQueueStore(file)

    private fun link(name: String) = QueuedLink(url = "https://$name.example", note = "about $name", project = 3)

    /** A computer that refuses what `no` has a reason for. */
    private class Desk(var no: (DaemonCall.SaveLink) -> CallError? = { null }) {
        val asked = mutableListOf<String>()

        fun call(call: DaemonCall): CallResult<Reply> {
            call as DaemonCall.SaveLink
            asked.add(call.url)
            no(call)?.let { return CallResult.Err(it) }
            return CallResult.Ok(Reply.LinkReply(SavedLink(id = asked.size.toLong(), url = call.url)))
        }
    }

    private val denied = CallError("denied", "Permission denied.")
    private val invalid = CallError("internal", "Enter a valid http:// or https:// URL.")

    @Test
    fun aRefusedLinkStaysAndTheNextOnesGoOut() = runTest {
        val queue = queue()
        for (name in listOf("a", "b", "c")) queue.enqueue(link(name))
        val desk = Desk { if ("a." in it.url) invalid else null }
        val saved = mutableListOf<String?>()
        queue.flush(desk::call) { saved.add(it?.url) }

        assertEquals(listOf("https://a.example", "https://b.example", "https://c.example"), desk.asked)
        assertEquals(listOf(null, "https://b.example", "https://c.example"), saved)
        assertEquals(listOf(link("a").copy(refused = invalid.message)), queue.all())
        assertEquals("the reason and all that was shared survive a restart", queue.all(), queue().all())
    }

    @Test
    fun itIsTriedAgainAndTakenOnceLinksIsBack() = runTest {
        val queue = queue()
        queue.enqueue(link("a"))
        queue.enqueue(link("b"))
        val desk = Desk { denied }
        queue.flush(desk::call)
        assertEquals("one try for each, however it ends", 2, desk.asked.size)
        assertEquals(listOf(LinkQueueStore.LINKS_OFF, LinkQueueStore.LINKS_OFF), queue().all().map { it.refused })

        desk.no = { null }
        desk.asked.clear()
        queue().flush(desk::call)
        assertEquals(listOf("https://a.example", "https://b.example"), desk.asked)
        assertFalse(file.exists())
    }

    @Test
    fun theSameRefusalIsToldOnce() = runTest {
        val queue = queue()
        queue.enqueue(link("a"))
        assertTrue("it only waits", queue.takeUntold().isEmpty())
        val desk = Desk { denied }
        queue.flush(desk::call)
        assertEquals(listOf("https://a.example"), queue.takeUntold().map { it.url })
        assertTrue(queue.takeUntold().isEmpty())

        // The next connection, and the next start of the app.
        queue.flush(desk::call)
        assertTrue(queue.takeUntold().isEmpty())
        val later = queue()
        later.flush(desk::call)
        assertTrue(later.takeUntold().isEmpty())

        // Another link, or another reason, is news.
        later.enqueue(link("b"))
        later.flush(desk::call)
        assertEquals(listOf("https://b.example"), later.takeUntold().map { it.url })
        desk.no = { if ("a." in it.url) invalid else denied }
        later.flush(desk::call)
        assertEquals(listOf(invalid.message), later.takeUntold().map { it.refused })
    }

    @Test
    fun whatNobodyWasToldOfIsToldAfterARestart() = runTest {
        val queue = queue()
        queue.enqueue(link("a"))
        queue.flush(Desk { denied }::call)
        assertEquals(1, queue().takeUntold().size)
        assertTrue(queue().takeUntold().isEmpty())
    }

    @Test
    fun aQueueOfTheInstalledVersionIsRead() = runTest {
        file.writeText(
            """[{"url":"https://a.example","title":null,"note":"later","source":"phone","project":3},""" +
                """{"url":"https://b.example","title":"B","note":null,"source":"phone","project":null}]""",
        )
        val queue = queue()
        assertEquals(
            listOf(
                QueuedLink(url = "https://a.example", note = "later", project = 3),
                QueuedLink(url = "https://b.example", title = "B"),
            ),
            queue.all(),
        )
        assertTrue(queue.takeUntold().isEmpty())
        val desk = Desk()
        queue.flush(desk::call)
        assertEquals(listOf("https://a.example", "https://b.example"), desk.asked)
        assertFalse(file.exists())
    }

    @Test
    fun aLostConnectionOrADaemonOnItsWayDownIsNoRefusal() = runTest {
        for (answer in listOf(CallResult.Disconnected, CallResult.Err(CallError("stopping", "The daemon was stopping.")))) {
            val queue = queue()
            queue.enqueue(link("a"))
            queue.enqueue(link("b"))
            var calls = 0
            queue.flush({ calls++; answer })
            assertEquals("the rest waits for the next connection", 1, calls)
            assertEquals(listOf(null, null), queue.all().map { it.refused })
        }
    }

    @Test
    fun twoReasonsToTryAtOnceSendNothingTwice() = runTest {
        val queue = queue()
        queue.enqueue(link("a"))
        queue.enqueue(link("b"))
        val desk = Desk()
        val gate = CompletableDeferred<Unit>()
        val slow: suspend (DaemonCall) -> CallResult<Reply> = {
            gate.await()
            desk.call(it)
        }
        launch { queue.flush(slow) }
        launch { queue.flush(slow) }
        runCurrent()
        // Thrown away while the first one is on its way.
        queue.remove(link("b"))
        gate.complete(Unit)
        runCurrent()
        assertEquals(listOf("https://a.example"), desk.asked)
        assertTrue(queue.all().isEmpty())
    }

    @Test
    fun aLinkThatIsThrownAwayDoesNotComeBackWithItsRefusal() = runTest {
        val queue = queue()
        queue.enqueue(link("a"))
        queue.flush({
            queue.remove(link("a"))
            CallResult.Err(denied)
        })
        assertTrue(queue.all().isEmpty())
        assertFalse(file.exists())

        // A refused one is thrown away as it is shown, with its reason.
        queue.enqueue(link("b"))
        queue.flush(Desk { denied }::call)
        queue.takeUntold()
        queue.remove(queue.all().single())
        assertFalse(file.exists())
    }

    @Test
    fun theWordsSayWhatAndWhy() {
        val a = QueuedLink(url = "https://a.example/post", refused = LinkQueueStore.LINKS_OFF)
        val b = QueuedLink(url = "https://b.example", title = "A title", refused = invalid.message)
        assertEquals("\"a.example/post\" was not saved. Links is turned off on the computer.", notSaved(listOf(a)))
        assertEquals("\"A title\" was not saved. ${invalid.message}", notSaved(listOf(b)))
        assertEquals("2 links were not saved, for different reasons.", notSaved(listOf(a, b)))
        assertEquals(
            "2 links were not saved. Links is turned off on the computer.",
            notSaved(listOf(a, b.copy(refused = a.refused))),
        )
        assertNull(a.shared.refused)
    }
}
