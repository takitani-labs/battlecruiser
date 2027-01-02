package com.takitanilabs.battlecruiser.data

import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.Prompt
import java.io.File
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

@OptIn(ExperimentalCoroutinesApi::class)
class PerComputerTest {
    @get:Rule
    val tmp = TemporaryFolder()

    private fun file(host: String?) = host?.let { File(tmp.root, "$it.json") }

    private fun writing() = PerComputer { host ->
        WritingStore(storageFile = file(host), callDaemon = { CallResult.Disconnected }, onChanged = {})
    }

    /** What the next start of the app finds. */
    private fun onDisk(host: String) = writing().of(host)

    @Test
    fun aReplyFromANotificationSurvivesTheLateSaveOfADraft() = runTest {
        val stores = writing()
        val typed = stores.of("desk")
        typed.type(1, Prompt("half a sentence"))
        // The save of the draft waits for half a second, and the laptop is chosen before that.
        launch {
            delay(500)
            typed.saveDraft(1)
        }
        stores.of("laptop").type(1, Prompt("of the laptop"))
        val reply = stores.of("desk").enqueueInlineReply(2, 3, "yes, go on") as InlineReply.Queued
        advanceUntilIdle()

        val later = onDisk("desk")
        assertEquals(listOf("yes, go on"), later.waitingSends(2).map { it.prompt.text })
        assertEquals("half a sentence", later.draft(1).mine.text)
        assertEquals(listOf(reply.message), typed.waitingSends(2))
        assertEquals("of the laptop", onDisk("laptop").draft(1).mine.text)
    }

    @Test
    fun goingAwayAndBackKeepsTheLastWords() = runTest {
        val stores = writing()
        val before = stores.of("desk")
        before.type(1, Prompt("first"))
        launch {
            delay(500)
            before.saveDraft(1)
        }
        stores.of("laptop")
        stores.of("desk").type(1, Prompt("first and second"))
        advanceUntilIdle()
        assertEquals("first and second", stores.of("desk").draft(1).mine.text)
        assertEquals("first and second", onDisk("desk").draft(1).mine.text)
    }

    @Test
    fun eachComputerHasOne() {
        val stores = writing()
        assertSame(stores.of("desk"), stores.of("desk"))
        assertNotSame(stores.of("desk"), stores.of("laptop"))
        assertSame(stores.of(null), stores.of(null))
    }

    @Test
    fun aQueuedLinkStaysWithItsComputer() {
        val queues = PerComputer { host -> LinkQueueStore(file(host)) }
        val desk = queues.of("desk")
        queues.of("laptop")
        desk.enqueue(QueuedLink(url = "https://a.example", project = 4))
        queues.of("desk").enqueue(QueuedLink(url = "https://b.example", project = 4))
        assertEquals(0, queues.of("laptop").count())
        desk.remove(QueuedLink(url = "https://a.example", project = 4))
        assertEquals(listOf("https://b.example"), LinkQueueStore(file("desk")).all().map { it.url })
        desk.remove(QueuedLink(url = "https://b.example", project = 4))
        assertFalse(file("desk")!!.exists())
    }
}
