package com.takitanilabs.battlecruiser.nav

import com.takitanilabs.battlecruiser.proto.Account
import com.takitanilabs.battlecruiser.proto.ThreadState
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/** Finding a thread and staying where one was in a list. */
@OptIn(ExperimentalCoroutinesApi::class)
class ListPlaceTest {
    private val accounts = listOf(claude, Account(2, "codex", "Codex", "Pessoal"))
    private val world = NavBuilder().build(
        input(
            listOf(
                thread(1, 1, title = "Configuração do deploy"),
                thread(2, 1, title = "Retry loop", openedBy = 1, account = 2),
                thread(3, 2, title = "Retry of the importer", branch = "fix/Importação"),
                thread(4, 2, title = "Deploy antigo", snoozed = 9),
                thread(5, 1, title = "Deploy velho", closed = 9),
            ),
            listOf(project(1, "Núcleo"), project(2, "Portal")),
            accounts,
        ),
    )

    private fun find(query: String, project: Long? = null): List<String> = runBlocking {
        ThreadSearch().find(world, project, query).rows.drawn()
    }

    @Test
    fun findsByTitleProjectAccountAndBranch() {
        assertEquals(listOf("1", "# 4", "4", "# 5", "5"), find("  DEPLOY "))
        assertEquals(listOf("1"), find("configuracao nucleo"))
        assertEquals(listOf("3"), find("portal RETRY"))
        assertEquals(listOf("3"), find("importacao fix"))
        assertEquals("a child without its parent", listOf("(1)", "- 2"), find("pessoal loop"))
        assertEquals(listOf("1", "# 5", "5"), find("deploy", project = 1))
        assertEquals(emptyList<String>(), find("deploy inexistente"))
        runBlocking {
            val found = ThreadSearch().find(world, null, "deploy")
            assertEquals(3, found.count)
            assertEquals("deploy", found.query)
        }
    }

    @Test
    fun seesARenameInTheNextSearch() = runBlocking {
        val search = ThreadSearch()
        val before = index(thread(1, title = "Old name"))
        assertEquals(1, search.find(before, null, "old").count)
        val after = index(thread(1, title = "New name"))
        assertEquals(0, search.find(after, null, "old").count)
        assertEquals(1, search.find(after, null, "new").count)
    }

    @Test
    fun findsProjectsWithoutThreads() {
        val index = NavBuilder().build(input(listOf(thread(1, 1)), listOf(project(1), project(2, "Ação", "/srv/acao-web"))))
        assertEquals(listOf(2L), findProjects(index.picker, "ACAO web").map { it.id })
        assertEquals(listOf(1L, 2L), findProjects(index.picker, " ").map { it.id })
    }

    @Test
    fun keepsTheRowThatWasOnTop() {
        val before = index(thread(1), thread(2), thread(3), thread(4), thread(5)).all.active
        // Heading, 5, 4, 3, 2, 1. The third row is on top, 12 pixels scrolled off.
        val anchor = Anchor(before, ListPosition(3, 12))
        assertEquals(ListPosition(3, 12), anchor.find(before))

        val more = index(thread(1), thread(2), thread(3), thread(4), thread(5), thread(6), thread(7)).all.active
        assertEquals(ListPosition(5, 12), anchor.find(more))

        val without = index(thread(1), thread(2), thread(4), thread(5)).all.active
        assertEquals("the next one of the section", ListPosition(3, 0), anchor.find(without))

        val moved = index(thread(1), thread(2), thread(3, state = ThreadState.Question), thread(4), thread(5)).all.active
        assertEquals(listOf("# Needs you", "3", "# Everything else", "5", "4", "2", "1"), moved.drawn())
        assertEquals("not after it to another section", ListPosition(5, 0), anchor.find(moved))

        val end = Anchor(before, ListPosition(5, 4))
        assertEquals("the nearest one before", ListPosition(3, 0), end.find(index(thread(3), thread(4), thread(5)).all.active))
        assertEquals("only the heading is left", ListPosition(0, 0), end.find(index(thread(90)).all.active))
        val elsewhere = index(thread(90, unseen = true), thread(91, unseen = true)).all.active
        assertEquals("nothing of it is left", ListPosition(2, 0), end.find(elsewhere))
        assertEquals(ListPosition.Top, end.find(emptyList()))
        assertEquals("at the top it stays", ListPosition.Top, Anchor(before, ListPosition.Top).find(more))
    }

    /** A map of 40,000 rows takes longer than a frame, so it is only for a row that went far. */
    @Test
    fun aRowThatMovedALittleIsFoundNearWhereItWas() {
        class Counted(private val rows: List<NavRow>) : AbstractList<NavRow>() {
            var looks = 0
            override val size get() = rows.size
            override fun get(index: Int): NavRow = rows[index].also { looks++ }
        }
        val rows = NavBuilder().build(large()).all.active
        val at = 20_000
        fun find(now: List<NavRow>): Pair<ListPosition, Int> {
            val counted = Counted(now)
            return Anchor(rows, ListPosition(at, 9)).find(counted) to counted.looks
        }
        assertEquals(ListPosition(at, 9) to 1, find(rows.toList()))
        for (moved in listOf(-64, -3, 1, 64)) {
            val now = if (moved < 0) rows.drop(-moved) else List(moved) { NavRow.Thread(-9L - it, 0) } + rows
            val (place, looks) = find(now)
            assertEquals(ListPosition(at + moved, 9), place)
            assertTrue("$looks looks", looks <= 129)
        }
        val far = find(rows.drop(500))
        assertEquals("still found", ListPosition(at - 500, 9), far.first)
        assertTrue(far.second > 30_000)
    }

    /** A count or a mark that comes up makes a tab wider, which moves the next one under the finger. */
    @Test
    fun theCountsOfAHeldStripStay() = runTest {
        val calm = NavBuilder().build(input(listOf(thread(1, 1), thread(2, 2))))
        val asks = NavBuilder().build(input(listOf(thread(1, 1, state = ThreadState.Question), thread(2, 2))))
        val still = Still(calm, backgroundScope)
        fun waiting() = still.shown.value.let { listOf(it.counts.waiting, it.projects.getValue(1).waiting) }
        still.hold("finger", true)
        still.offer(asks)
        assertEquals(listOf(0, 0), waiting())
        assertEquals(ThreadState.Idle, still.shown.value.threads.getValue(1).state)
        still.hold("finger", false)
        advanceTimeBy(301)
        runCurrent()
        assertEquals(listOf(1, 1), waiting())
        assertEquals(ThreadState.Question, still.shown.value.threads.getValue(1).state)
    }

    @Test
    fun aDragLeadsToWhatWasThereWhenItBegan() {
        val before = index(thread(1), thread(2), thread(3))
        val begun = Neighbours(before.tabs(1), 1)
        assertEquals(2L, begun.at(1, before, shown = 1))
        assertNull(begun.at(-1, before, shown = 1))

        val closed = index(thread(1), thread(2, closed = 9), thread(3))
        assertEquals("a new drag", 3L, Neighbours(closed.tabs(1), 1).at(1, closed, shown = 1))
        assertNull("not 3, which took its place", begun.at(1, closed, shown = 1))
        assertNull("gone", begun.at(1, index(thread(1), thread(3)), shown = 1))
        assertNull("a notification opened another one", begun.at(1, before, shown = 3))
        val more = index(thread(1), thread(2), thread(3), thread(4))
        assertEquals(2L, begun.at(1, more, shown = 1))
    }

    @Test
    fun aHeldListStaysAsItIs() = runTest {
        val first = index(thread(1), thread(2)).all
        val still = Still(first, backgroundScope)
        still.hold("finger", true)
        still.offer(index(thread(2)).all)
        still.offer(index(thread(1, title = "renamed"), thread(3)).all)
        val latest = index(thread(1, state = ThreadState.Question), thread(3), thread(4)).all
        still.offer(latest)
        assertSame(first, still.shown.value)

        // The finger lets go while the list still flings.
        still.hold("scroll", true)
        still.hold("finger", false)
        advanceTimeBy(5_000)
        runCurrent()
        assertSame(first, still.shown.value)

        still.hold("scroll", false)
        advanceTimeBy(299)
        runCurrent()
        assertSame(first, still.shown.value)
        assertTrue(still.holds)
        advanceTimeBy(2)
        runCurrent()
        assertSame(latest, still.shown.value)
        assertFalse(still.holds)

        val next = index(thread(9)).all
        still.offer(next)
        assertSame("nobody touches it", next, still.shown.value)
    }

    @Test
    fun aNewTouchWithinTheQuietTimeHoldsOn() = runTest {
        val still = Still("a", backgroundScope)
        still.hold("finger", true)
        still.offer("b")
        still.hold("finger", false)
        advanceTimeBy(200)
        still.hold("finger", true)
        advanceTimeBy(1_000)
        runCurrent()
        assertEquals("a", still.shown.value)
        still.replace("asked for")
        assertEquals("asked for", still.shown.value)
        still.release()
        assertEquals("asked for", still.shown.value)

        still.hold("finger", true)
        still.offer("c")
        still.offer("asked for")
        still.release()
        assertEquals("it came back to what is shown", "asked for", still.shown.value)
    }

    @Test
    fun aDragMovesOneStepOrNone() {
        fun step(offset: Float, velocity: Float = 0f) = swipeStep(offset, 1_000f, velocity, 800f, 40f)
        assertEquals(0, step(0f))
        assertEquals(0, step(-300f))
        assertEquals(1, step(-334f))
        assertEquals(-1, step(334f))
        assertEquals(1, step(-60f, -900f))
        assertEquals("too short for a fling", 0, step(-30f, -5_000f))
        assertEquals("flung back", 0, step(-600f, 900f))
        assertEquals(1, step(-9_000f, -90_000f))
        assertEquals(0, swipeStep(-10f, 0f, 0f, 800f, 40f))
    }

    @Test
    fun theNeighbourOfAPlace() {
        val order = listOf(null, 5L, 6L)
        assertEquals(1, neighbourPlace(order, null, 1))
        assertNull(neighbourPlace(order, null, -1))
        assertNull(neighbourPlace(order, 6, 1))
        assertEquals("one that is not in the strip stands after the last", 2, neighbourPlace(order, 99, -1))
        assertNull(neighbourPlace(order, 99, 1))

        val tabs = listOf(5L, 6L, 7L).map { Tab(it, nested = false, last = false) }
        assertEquals(7L, neighbourTab(tabs, 6, 1))
        assertNull(neighbourTab(tabs, 7, 1))
        assertNull(neighbourTab(tabs, 5, -1))
        assertEquals(5L, neighbourTab(tabs, 99, 1))
        assertEquals(7L, neighbourTab(tabs, 99, -1))
        assertNull(neighbourTab(emptyList(), 99, 1))
    }
}
