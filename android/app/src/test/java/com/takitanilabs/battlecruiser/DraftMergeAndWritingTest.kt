package com.takitanilabs.battlecruiser

import com.takitanilabs.battlecruiser.data.DraftMerge
import com.takitanilabs.battlecruiser.data.WritingStore
import com.takitanilabs.battlecruiser.proto.CallError
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.proto.Prompt
import com.takitanilabs.battlecruiser.proto.Reply
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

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
}
