package com.takitanilabs.battlecruiser.nav

import androidx.lifecycle.SavedStateHandle
import com.takitanilabs.battlecruiser.ShellSource
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.data.SharedLinkDraft
import com.takitanilabs.battlecruiser.model.TranscriptEngine
import com.takitanilabs.battlecruiser.net.HostConfig
import com.takitanilabs.battlecruiser.proto.Append
import com.takitanilabs.battlecruiser.proto.Content
import com.takitanilabs.battlecruiser.proto.Item
import com.takitanilabs.battlecruiser.proto.Page
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.proto.ThreadState
import com.takitanilabs.battlecruiser.proto.Transcript
import com.takitanilabs.battlecruiser.proto.Turn
import com.takitanilabs.battlecruiser.service.ThreadAddress
import com.takitanilabs.battlecruiser.ui.screens.Overlays
import com.takitanilabs.battlecruiser.ui.screens.RootSheet
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class NavigatorTest {
    private val memory = MapMemory()

    private fun TestScope.navigator(source: MutableStateFlow<NavInput>): Navigator {
        val navigator = Navigator(backgroundScope, StandardTestDispatcher(testScheduler), memory)
        navigator.follow(source)
        return navigator
    }

    /** Two computers that number their projects and threads alike. */
    private fun world(host: String, vararg open: Long, order: Int = 0) =
        input(open.map { thread(it, project = it % 3 + 1) }, (1L..3L).map { project(it, "$host $it") }, host = host, order = order)

    @Test
    fun eachComputerKeepsItsOwnPlace() = runTest {
        val source = MutableStateFlow(world("desk", 1, 2, 3, 4))
        val navigator = navigator(source)
        navigator.showHost("desk")
        runCurrent()
        navigator.selectProject(2)
        navigator.opened(4, 2)

        navigator.showHost("laptop")
        assertNull("nothing of the other computer", navigator.home.value.project)
        assertTrue(navigator.index.value.threads.isEmpty())
        source.value = world("laptop", 1, 2, 3, 4)
        runCurrent()
        navigator.selectProject(3)
        navigator.opened(2, 3)
        assertEquals("laptop 2", navigator.index.value.projectName(2))

        // The process ended, and only what was written is left.
        val again = navigator(source)
        again.showHost("laptop")
        runCurrent()
        assertEquals(3L, again.home.value.project)
        assertEquals(2L, again.lastThread(again.index.value, 3))
        again.showHost("desk")
        assertEquals(2L, again.home.value.project)
        source.value = world("desk", 1, 2, 3, 4)
        runCurrent()
        assertEquals(4L, again.lastThread(again.index.value, 2))
        assertNull(again.lastThread(again.index.value, 3))
        assertNull("All has no thread of its own", again.lastThread(again.index.value, null))
    }

    @Test
    fun aNewPairingOfTheSameComputerKeepsThePlaceWithNothingOpen() = runTest {
        val source = MutableStateFlow(world("desk", 1, 2, 3, 4))
        val navigator = navigator(source)
        navigator.showHost("desk")
        runCurrent()
        val rows = navigator.index.value.all.active
        val fresh = navigator.next(null, tabs = false)
        navigator.keepAnchor("desk", null, Anchor(rows, ListPosition(2, 30)))
        navigator.revealThread(2, 4)
        navigator.opened(4, 2)

        navigator.showHost("desk")
        assertEquals(2L, navigator.home.value.project)
        assertEquals(4L, navigator.lastThread(navigator.index.value, 2))
        assertEquals(ListPosition(2, 30), navigator.anchor(null)?.position)
        assertNull("no row of before is looked for", navigator.reveal.value)
        navigator.selectProject(null)
        assertEquals("the thread of before is not open any more", fresh, navigator.next(null, tabs = false))
    }

    @Test
    fun aProjectThatIsGoneLeadsToAll() = runTest {
        memory.keepProject("desk", 2)
        memory.keepLastThread("desk", 2, 1)
        val source = MutableStateFlow(NavInput("desk", emptyMap(), emptyMap(), emptyMap(), ready = false))
        val navigator = navigator(source)
        navigator.showHost("desk")
        runCurrent()
        assertFalse(navigator.index.value.ready)
        assertEquals("without a cache it waits for the computer", 2L, navigator.home.value.project)

        source.value = world("desk", 1)
        runCurrent()
        navigator.reconcile { navigator.index.value.knows(it) }
        assertEquals(2L, navigator.home.value.project)
        assertEquals(1L, navigator.lastThread(navigator.index.value, 2))

        navigator.reconcile { false }
        assertNull(navigator.home.value.project)
        assertNull(memory.project("desk"))
        assertEquals("the thread of it is not forgotten", 1L, memory.lastThread("desk", 2))
    }

    @Test
    fun onlyAnOpenThreadOfTheProjectIsResumed() = runTest {
        val navigator = navigator(MutableStateFlow(world("desk", 1)))
        navigator.showHost("desk")
        for (id in 1L..4L) memory.keepLastThread("desk", id, id)
        val index = index(thread(1, 1), thread(2, 2, snoozed = 5), thread(3, 3, closed = 5), thread(4, 1), thread(5, 4))
            .let { NavBuilder().build(input(it.threads.values.toList())) }
        assertEquals(1L, navigator.lastThread(index, 1))
        assertNull("snoozed", navigator.lastThread(index, 2))
        assertNull("closed", navigator.lastThread(index, 3))
        assertNull("of another project", navigator.lastThread(index, 4))
        assertNull("unknown", navigator.lastThread(index, 77))
    }

    @Test
    fun aLateIndexOfAnotherComputerIsDropped() = runTest {
        val source = MutableStateFlow(world("desk", 1, 2, 3))
        val navigator = navigator(source)
        navigator.showHost("desk")
        navigator.showHost("laptop")
        runCurrent()
        assertEquals("laptop", navigator.index.value.host)
        assertTrue(navigator.index.value.threads.isEmpty())
    }

    @Test
    fun everyProjectKeepsItsSearchFoldsAndPlace() = runTest {
        val navigator = navigator(MutableStateFlow(world("desk", 1, 2, 3)))
        navigator.showHost("desk")
        runCurrent()
        val rows = navigator.index.value.all.active
        navigator.changeHome { it.copy(query = "retry", closedOpen = true) }
        navigator.keepAnchor("desk", null, Anchor(rows, ListPosition(2, 30)))
        navigator.keepAnchor("desk", null, Anchor(rows, ListPosition(1, 5)), "retry")
        navigator.selectProject(2)
        assertEquals(HomeState(), navigator.home.value.state)
        assertNull(navigator.anchor(2))
        navigator.selectProject(null)
        assertEquals(HomeState(query = "retry", closedOpen = true), navigator.home.value.state)
        assertEquals(ListPosition(1, 5), navigator.anchor(null, "retry")?.position)
        assertNull("other results start at the top", navigator.anchor(null, "retr"))
        assertEquals("the search is cleared", ListPosition(2, 30), navigator.anchor(null)?.position)

        navigator.revealThread(3, 2)
        assertEquals(3L, navigator.home.value.project)
        assertEquals(2L, navigator.reveal.value)
        navigator.forget("desk")
        assertNull(navigator.anchor(null))
        assertNull(memory.project("desk"))
    }

    @Test
    fun withoutTabsTheNeighbourIsTheNextRowOfHome() = runTest {
        val source = MutableStateFlow(input(listOf(thread(1, 1), thread(2, 1), thread(3, 2), thread(4, 1), thread(5, 1, closed = 4))))
        val navigator = navigator(source)
        navigator.showHost("desk")
        runCurrent()
        navigator.opened(2, 1)
        assertEquals(NextThread(4, attention = false, asks = false), navigator.next(2, tabs = true))
        assertEquals("Home shows 4, 3, 2, 1", 1L, navigator.next(2, tabs = false)?.id)

        navigator.changeHome { it.copy(query = "thread") }
        val found = navigator.find(navigator.index.value, null, "thread")
        navigator.keepFound("desk", null, found)
        assertEquals(listOf(4L, 3L, 2L, 1L, 5L), found.rows.threads())
        navigator.opened(1, 1)
        assertEquals("closed ones are no neighbours", 4L, navigator.next(1, tabs = false)?.id)
    }

    @Test
    fun aStreamingAnswerCostsTheListsNothing() = runTest {
        val large = large()
        val item = Item(2, 1, 0, null, "running", Content.Text(""))
        val ui = MutableStateFlow(
            UiState(
                activeHost = HostConfig("desk", "https://desk.test", "desk", "", "", "", 0),
                shell = ShellSource.Live,
                accounts = large.accounts,
                projects = large.projects,
                threads = large.threads,
                selectedThreadId = 40_000L,
                transcript = Transcript(Page(listOf(Turn(1, 1, false, 0)), listOf(item), null)),
            ),
        )
        val navigator = Navigator(backgroundScope, StandardTestDispatcher(testScheduler), memory)
        navigator.follow(ui.map { it.navInput() })
        navigator.showHost("desk")
        runCurrent()
        val index = navigator.index.value
        assertEquals(40_000, index.threads.size)
        val before = navigator.meter.snapshot()
        assertEquals(listOf(1, 1, 1, 0, 1), before)

        var said = 0L
        repeat(1_500) { n ->
            val text = "palavra $n "
            val next = TranscriptEngine.append(ui.value.transcript!!, Append(40_000, 2, said, text))
            assertNotNull(next)
            said += text.toByteArray().size
            ui.update { it.copy(transcript = next) }
            runCurrent()
        }
        assertEquals(said, (ui.value.transcript!!.page.items.single().content as Content.Text).text.toByteArray().size.toLong())
        ui.update { it.copy(selectedThreadId = 39_999L, openingThread = true, foreground = true) }
        runCurrent()
        assertEquals(before, navigator.meter.snapshot())
        assertTrue(index === navigator.index.value)

        ui.update { it.copy(threads = it.threads + (1L to it.threads.getValue(1L).copy(state = ThreadState.Question))) }
        runCurrent()
        assertEquals(listOf(2, 2, 2, 0, 2), navigator.meter.snapshot())
        assertNotEquals(index.counts, navigator.index.value.counts)
        assertEquals(201, navigator.index.value.counts.waiting)
    }

    @Test
    fun onlyAnEndThatStaysInViewIsToldAsRead() = runTest {
        var watched = 1L
        val told = ArrayList<Pair<Long, Long>>()
        val receipts = ReadReceipts(backgroundScope, { it == watched }, { thread, turn -> told.add(thread to turn) })

        receipts.atEnd(1, turn = 10, unseen = true)
        advanceTimeBy(999)
        assertTrue(told.isEmpty())
        receipts.leave()
        watched = 2
        advanceTimeBy(5_000)
        assertTrue("left before the second was over", told.isEmpty())

        receipts.atEnd(2, turn = 20, unseen = true)
        watched = 3
        advanceTimeBy(5_000)
        assertTrue("another one is on screen", told.isEmpty())

        watched = 2
        receipts.atEnd(2, turn = 20, unseen = true)
        advanceTimeBy(1_001)
        assertEquals(listOf(2L to 20L), told)
        receipts.atEnd(2, turn = 20, unseen = false)
        advanceTimeBy(5_000)
        assertEquals("once is enough", 1, told.size)
        receipts.atEnd(2, turn = 21, unseen = true)
        advanceTimeBy(1_001)
        assertEquals(listOf(2L to 20L, 2L to 21L), told)

        receipts.reset()
        receipts.atEnd(2, turn = 21, unseen = false)
        advanceTimeBy(1_001)
        assertEquals("another computer knows nothing of it", 3, told.size)
    }

    /** The composition has nothing new to report then, so the receipt has to remember it by itself. */
    @Test
    fun anEndThatCouldNotBeToldIsToldLater() = runTest {
        var front = false
        var connected = true
        val told = ArrayList<Long>()
        val receipts = ReadReceipts(backgroundScope, { front }, { _, turn -> connected && told.add(turn) })

        receipts.atEnd(1, turn = 10, unseen = true)
        advanceTimeBy(5_000)
        assertTrue("the turn ended while another app was in front", told.isEmpty())
        front = true
        receipts.again()
        advanceTimeBy(999)
        assertTrue(told.isEmpty())
        advanceTimeBy(2)
        assertEquals(listOf(10L), told)
        receipts.again()
        advanceTimeBy(5_000)
        assertEquals("once is enough", listOf(10L), told)

        receipts.atEnd(1, turn = 11, unseen = true)
        advanceTimeBy(500)
        front = false
        advanceTimeBy(5_000)
        assertEquals("left within the second", listOf(10L), told)
        front = true
        receipts.again()
        advanceTimeBy(1_001)
        assertEquals(listOf(10L, 11L), told)

        connected = false
        receipts.atEnd(1, turn = 12, unseen = true)
        advanceTimeBy(5_000)
        connected = true
        receipts.again()
        advanceTimeBy(1_001)
        assertEquals("the connection was away", listOf(10L, 11L, 12L), told)

        receipts.atEnd(1, turn = 13, unseen = true)
        receipts.leave()
        receipts.again()
        advanceTimeBy(5_000)
        assertEquals("scrolled up or gone", 3, told.size)
    }

    @Test
    fun aThreadThatIsNewerThanTheIndexIsRevealedWhenItIsThere() = runTest {
        val source = MutableStateFlow(world("desk", 1, 2, 4))
        val navigator = navigator(source)
        fun take() = navigator.index.value.let { index ->
            navigator.takeReveal(index, RowList.of(index.listing(navigator.home.value.project), snoozedOpen = false, closedOpen = false))
        }
        navigator.showHost("desk")
        navigator.revealThread(2, 7)
        assertNull("no list yet", take())
        runCurrent()
        assertNull("the index is older than the thread", take())
        assertEquals(7L, navigator.reveal.value)

        source.value = world("desk", 1, 2, 4, 7)
        runCurrent()
        val at = take()
        assertEquals(7L, (navigator.index.value.listing(2).active[at!!] as NavRow.Thread).id)
        assertNull("once", navigator.reveal.value)

        source.value = input(
            listOf(thread(1, 2), thread(4, 2, closed = 9), thread(7, 2)),
            (1L..3L).map { project(it, "desk $it") },
            host = "desk",
        )
        runCurrent()
        navigator.revealThread(2, 4)
        assertNull("it has no row while the closed ones are folded", take())
        assertNull("so it is given up", navigator.reveal.value)
    }

    @Test
    fun theSameWordsAreLookedForInAllProjects() = runTest {
        val navigator = navigator(MutableStateFlow(world("desk", 1, 2, 3, 4)))
        navigator.showHost("desk")
        runCurrent()
        navigator.changeHome { it.copy(query = "old words of all") }
        navigator.selectProject(2)
        navigator.changeHome { it.copy(query = "Thread 3", closedOpen = true) }
        assertEquals(0, navigator.find(navigator.index.value, 2, "Thread 3").count)

        navigator.searchAll()
        val home = navigator.home.value
        assertNull(home.project)
        assertEquals("Thread 3", home.state.query)
        assertTrue(3L in navigator.find(navigator.index.value, home.project, home.state.query).rows.threads())
        assertEquals("the project keeps its own", "Thread 3", navigator.homeState(2).query)
    }

    @Test
    fun lookingAroundMarksNothing() = runTest {
        val told = ArrayList<Pair<Long, Long>>()
        val over = Overlays(SavedStateHandle())
        var asked = ActionState()
        var ui = UiState(selectedThreadId = 4, foreground = true)
        val receipts = ReadReceipts(backgroundScope, { ui.shows(it) }, { thread, turn -> told.add(thread to turn) })
        // As the app does it after each change.
        fun settle() {
            val before = ui.covered
            ui = ui.copy(covered = over.cover || asked.question != null)
            if (before && !ui.covered) receipts.again()
        }
        val covers = listOf<Pair<String, (Boolean) -> Unit>>(
            "switcher" to { over.sheet = RootSheet.Switcher.takeIf { _ -> it } },
            "settings" to { over.sheet = RootSheet.Settings.takeIf { _ -> it } },
            "menu" to { over.menu = ThreadAddress("desk", 4).takeIf { _ -> it } },
            "picture" to { over.picture = Picture("one", 1, 1, 1).takeIf { _ -> it } },
            "link" to { over.share(SharedLinkDraft().takeIf { _ -> it }) },
            "pairing" to { over.pair("".takeIf { _ -> it }) },
            "question" to { asked = if (it) ActionState(questions = listOf(CloseQuestion(3, "", ""))) else ActionState() },
        )
        for ((turn, cover) in covers.withIndex()) {
            val (what, set) = cover
            set(true)
            settle()
            receipts.atEnd(4, turn.toLong(), unseen = true)
            advanceTimeBy(10_000)
            assertEquals("under the $what", turn, told.size)
            set(false)
            settle()
            advanceTimeBy(999)
            assertEquals("the usual second after the $what", turn, told.size)
            advanceTimeBy(2)
            assertEquals(4L to turn.toLong(), told.last())
        }

        receipts.atEnd(4, 90, unseen = true)
        advanceTimeBy(500)
        over.sheet = RootSheet.Switcher
        settle()
        advanceTimeBy(10_000)
        assertEquals("covered within the second", covers.size, told.size)
        ui = ui.copy(selectedThreadId = 3)
        over.sheet = null
        settle()
        advanceTimeBy(10_000)
        assertEquals("another one was chosen there", covers.size, told.size)
    }

    @Test
    fun theStripOfEachComputerKeepsItsPlace() = runTest {
        val navigator = navigator(MutableStateFlow(world("desk", 1, 2, 3)))
        navigator.showHost("desk")
        val left = StripPlace(ListPosition(7, 12), listOf(1L, 2L) to null)
        navigator.keepStripPlace("desk", left)
        assertEquals(left, navigator.stripPlace())
        navigator.showHost("laptop")
        assertEquals(StripPlace(ListPosition.Top, null), navigator.stripPlace())
        navigator.showHost("desk")
        assertEquals("the same selection and order do not move it", listOf(1L, 2L) to null, navigator.stripPlace().shown)
    }

    @Test
    fun theNextRowOfALongHomeIsFoundWithoutAList() = runTest {
        val large = large()
        val all = NavBuilder().build(large).all.active
        val navigator = navigator(MutableStateFlow(large))
        navigator.showHost("desk")
        runCurrent()
        val ids = all.threads()
        val seen = HashSet<Long>()
        // A wrong neighbour would leave some out or go in circles. The threads that wait come first, so none is asked for.
        for (at in listOf(0, 1, ids.size / 2, ids.size - 2, ids.size - 1)) {
            var looked = 0
            val rows = all.indexOfFirst { it is NavRow.Thread && it.id == ids[at] }
            val next = threadAfter(rows, all.size) {
                looked++
                (all[it] as? NavRow.Thread)?.id
            }
            assertEquals(ids[(at + 1) % ids.size], next)
            assertTrue("$looked places", looked <= 6)
            seen.add(next!!)
        }
        assertEquals(5, seen.size)
        assertNull(threadAfter(-1, 0) { it.toLong() })
    }
}
