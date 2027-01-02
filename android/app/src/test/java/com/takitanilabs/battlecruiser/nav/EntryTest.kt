package com.takitanilabs.battlecruiser.nav

import com.takitanilabs.battlecruiser.ShellSource
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.net.HostConfig
import com.takitanilabs.battlecruiser.nav.Entry.Step
import com.takitanilabs.battlecruiser.service.ThreadAddress
import org.junit.Assert.assertEquals
import org.junit.Test

/** Both computers have a thread 20. */
class EntryTest {
    private val desk = computer("desk", "Desk")
    private val laptop = computer("laptop", "Laptop")
    private val onDesk = thread(20, project = 1, title = "On the desk")
    private val onLaptop = thread(20, project = 2, title = "On the laptop")

    private val atDesk = UiState(
        hosts = listOf(desk, laptop),
        activeHost = desk,
        shell = ShellSource.Live,
        threads = mapOf(20L to onDesk),
    )

    /** What `showHost` leaves: the computer is chosen, and nothing is known of it yet. */
    private val atLaptop = atDesk.copy(activeHost = laptop, shell = ShellSource.None, threads = emptyMap())

    private fun computer(id: String, label: String) =
        HostConfig(id = id, label = label, baseUrl = "http://$id:7447", cookieName = "", token = "", secret = "", pairedAt = 0L)

    private fun entry(host: String, thread: Long = 20) = Entry().apply { ask(ThreadAddress(host, thread)) }

    @Test
    fun aKnownThreadOfThisComputerOpensOnce() {
        val entry = entry("desk")
        assertEquals(Step.Open(onDesk), entry.next(atDesk))
        assertEquals(Step.Wait, entry.next(atDesk))
    }

    @Test
    fun theSameNumberOnAnotherComputerIsAnotherThread() {
        val entry = entry("laptop")
        assertEquals("not the 20 that is at hand", Step.Switch(ThreadAddress("laptop", 20)), entry.next(atDesk))
        assertEquals("nothing is known of it yet", Step.Wait, entry.next(atLaptop))
        assertEquals(
            Step.Open(onLaptop),
            entry.next(atLaptop.copy(shell = ShellSource.Live, threads = mapOf(20L to onLaptop))),
        )
    }

    @Test
    fun aListFromTheCacheIsEnoughToOpenAndNotToRefuse() {
        val cached = atLaptop.copy(shell = ShellSource.Cached, threads = mapOf(7L to thread(7)))
        val entry = entry("laptop")
        assertEquals("the thread may be newer than the cache", Step.Wait, entry.next(cached))
        assertEquals(Step.Open(onLaptop), entry.next(cached.copy(threads = mapOf(20L to onLaptop))))
    }

    @Test
    fun aThreadThatIsGoneIsRefusedOnce() {
        val entry = entry("laptop")
        val live = atLaptop.copy(shell = ShellSource.Live, threads = mapOf(7L to thread(7)))
        assertEquals(Step.Refuse("That conversation is not on Laptop any more."), entry.next(live))
        assertEquals(Step.Wait, entry.next(live))
    }

    @Test
    fun aComputerThatIsNoLongerPairedIsNotChosen() {
        val entry = entry("laptop")
        val alone = atDesk.copy(hosts = listOf(desk))
        assertEquals(
            Step.Refuse("This phone is no longer paired with the computer of that conversation."),
            entry.next(alone),
        )
        assertEquals(Step.Wait, entry.next(alone))
    }

    @Test
    fun aComputerThatIsChosenByHandInTheMeantimeStays() {
        val entry = entry("laptop")
        assertEquals(Step.Switch(ThreadAddress("laptop", 20)), entry.next(atDesk))
        assertEquals("the laptop is off", Step.Wait, entry.next(atLaptop))
        // What the controller does whenever another computer is shown.
        entry.drop()
        assertEquals("no thread, no words and no way back", Step.Wait, entry.next(atDesk))
        assertEquals("nor later", Step.Wait, entry.next(atLaptop.copy(shell = ShellSource.Live)))
    }

    @Test
    fun theLastOneThatWasAskedForCounts() {
        val entry = entry("laptop")
        entry.ask(ThreadAddress("desk", 20))
        assertEquals(Step.Open(onDesk), entry.next(atDesk))
    }
}
