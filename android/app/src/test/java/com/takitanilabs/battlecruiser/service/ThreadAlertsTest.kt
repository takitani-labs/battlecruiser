package com.takitanilabs.battlecruiser.service

import com.takitanilabs.battlecruiser.nav.thread
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ThreadAlertsTest {
    private fun alert(before: ThreadInfo?, after: ThreadInfo, asks: Boolean = true, ends: Boolean = true) =
        ThreadAlerts.of(before, after, asks, ends)?.body

    private val working = thread(1, state = ThreadState.Working)

    @Test
    fun saysWhatHappenedToAnOpenThread() {
        assertEquals("Done", alert(working, thread(1, unseen = true)))
        assertEquals("Failed", alert(working, thread(1, state = ThreadState.Failed, unseen = true)))
        assertEquals("Reached usage limit", alert(working, thread(1, state = ThreadState.Limited(null), unseen = true)))
        assertEquals("Running in the background", alert(working, thread(1, state = ThreadState.Background, unseen = true)))
        assertEquals("Waiting for your approval", alert(working, thread(1, state = ThreadState.Approval)))
        assertEquals("Has a question for you", alert(null, thread(1, state = ThreadState.Question)))
        assertNull("read on the computer", alert(working, thread(1)))
        assertNull("nothing new", alert(thread(1), thread(1, unseen = true)))
        assertNull(alert(working, thread(1, unseen = true), ends = false))
        assertNull(alert(working, thread(1, state = ThreadState.Question), asks = false))
    }

    @Test
    fun aSnoozedThreadIsSilentUntilItAsksAgain() {
        val asleep = thread(1, state = ThreadState.Working, snoozed = 50)
        assertNull("it finishes", alert(asleep, thread(1, unseen = true, snoozed = 50)))
        assertNull("it fails", alert(asleep, thread(1, state = ThreadState.Failed, unseen = true, snoozed = 50)))

        val asks = thread(1, state = ThreadState.Question)
        assertNull("put away while it asks", alert(asks, asks.copy(snoozed = 60)))
        assertNull("only brought back", alert(asks.copy(snoozed = 60), asks))

        assertEquals("a new question wakes it", "Has a question for you", alert(asleep, asks))
        assertNull("a closed one says nothing", alert(working, thread(1, unseen = true, closed = 70)))
    }

    @Test
    fun anAddressIsOfOneComputer() {
        val desk = ThreadAddress("desk.tail1234.ts.net:7447", 7)
        val laptop = ThreadAddress("laptop.tail1234.ts.net:7447", 7)
        assertEquals(desk, ThreadAddress.parse(desk.uri))
        assertEquals(laptop, ThreadAddress.ofTag(laptop.tag))
        assertNotEquals(desk.uri, laptop.uri)
        assertNotEquals(desk.tag, laptop.tag)
        for (bad in listOf(null, "", "battlecruiser-thread:", "battlecruiser-thread::7", "battlecruiser-thread:desk", "battlecruiser-thread:desk:x", "battlecruiser-thread:desk:0", "https://desk:7", "battlecruiser-thread:desk:-7")) {
            assertNull("$bad", ThreadAddress.parse(bad))
        }
        assertFalse(desk.uri.contains("token"))
    }
}
