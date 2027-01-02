package com.takitanilabs.battlecruiser.nav

import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NavIndexTest {
    private val states = listOf(
        ThreadState.Approval, ThreadState.Question, ThreadState.Working, ThreadState.Background,
        ThreadState.Limited(9_000L), ThreadState.Limited(null), ThreadState.Failed, ThreadState.Idle,
        ThreadState.Unknown("new_state"),
    )

    @Test
    fun everyStateFallsIntoOnePlace() {
        val threads = ArrayList<ThreadInfo>()
        var id = 0L
        for (state in states) {
            for (unseen in listOf(false, true)) {
                threads.add(thread(++id, state = state, unseen = unseen))
                threads.add(thread(++id, state = state, unseen = unseen, snoozed = 50))
                threads.add(thread(++id, state = state, unseen = unseen, closed = 60))
                threads.add(thread(++id, state = state, unseen = unseen, snoozed = 50, closed = 60))
            }
        }
        val index = index(*threads.toTypedArray())

        fun expected(thread: ThreadInfo): Section = when (thread.state) {
            ThreadState.Approval, ThreadState.Question -> Section.NeedsYou
            ThreadState.Working -> Section.Working
            ThreadState.Failed -> Section.ToRead
            ThreadState.Background -> if (thread.unseen) Section.ToRead else Section.Working
            else -> if (thread.unseen) Section.ToRead else Section.Rest
        }
        val open = threads.filter { it.closed == null && it.snoozed == null }
        assertEquals(2 * states.size, open.size)
        val sections = index.all.active.sections()
        for (section in Section.entries) {
            val ids = open.filter { expected(it) == section }.map { it.id }.toSet()
            assertEquals(section.title, ids, sections[section].orEmpty().toSet())
            assertEquals(section.title, ids.size, index.all.counts[section.ordinal])
        }
        assertEquals(
            open.filter { expected(it) == Section.NeedsYou || expected(it) == Section.ToRead }.map { it.id }.toSet(),
            index.attention.toSet(),
        )
        for (thread in threads) {
            val standing = when {
                thread.closed != null -> Standing.Closed
                thread.snoozed != null -> Standing.Snoozed
                else -> Standing.Open
            }
            assertEquals(standing, thread.standing)
            if (standing != Standing.Open) assertNull(thread.attentionTier)
        }
        assertEquals(threads.count { it.standing == Standing.Snoozed }, index.all.snoozed.size)
        assertEquals(threads.count { it.standing == Standing.Closed }, index.all.closed.size)
        assertEquals(OpenCounts(open = 18, waiting = 4, working = 2), index.counts)
    }

    @Test
    fun whatIsToReadAndWhatOnlyRuns() {
        assertEquals(Section.ToRead, thread(1, state = ThreadState.Failed, unseen = false).section)
        assertEquals(Section.ToRead, thread(1, state = ThreadState.Background, unseen = true).section)
        assertEquals(Section.ToRead, thread(1, state = ThreadState.Limited(5), unseen = true).section)
        assertEquals(Section.Working, thread(1, state = ThreadState.Background, unseen = false).section)
        assertEquals(Section.Working, thread(1, state = ThreadState.Working, unseen = true).section)

        val index = index(thread(1, state = ThreadState.Approval, unseen = true), thread(2), thread(3, unseen = true))
        assertEquals(1, index.counts.waiting)
        assertEquals(1, index.projects.getValue(1).waiting)
        assertEquals(listOf(1L, 3L), index.attention)
    }

    @Test
    fun holdsTheDesktopAsItReallyLooks() {
        var id = 0L
        val threads = ArrayList<ThreadInfo>()
        repeat(95) { n -> threads.add(thread(++id, project = n % 26 + 1L, unseen = n % 4 == 0)) }
        repeat(3) { n -> threads.add(thread(++id, project = n + 1L, snoozed = 100L + n)) }
        repeat(177) { n -> threads.add(thread(++id, project = n % 31 + 1L, closed = 200L + n)) }
        val index = NavBuilder().build(input(threads, (1L..31L).map { project(it) }))

        assertEquals("All and 26 projects", 27, index.strip.size + 1)
        assertEquals("All and 31 projects", 32, index.picker.size + 1)
        assertEquals((1L..31L).toSet(), index.picker.map { it.id }.toSet())

        val shut = RowList.of(index.all, snoozedOpen = false, closedOpen = false)
        assertEquals(95, shut.threads().size)
        assertEquals(95, shut.threads().toSet().size)
        assertEquals(
            listOf(NavRow.Disclosure(Standing.Snoozed, 3, false), NavRow.Disclosure(Standing.Closed, 177, false)),
            shut.filterIsInstance<NavRow.Disclosure>(),
        )
        val all = RowList.of(index.all, snoozedOpen = true, closedOpen = true)
        assertEquals(threads.map { it.id }.toSet(), all.threads().toSet())
        assertEquals(275, all.threads().size)
        assertEquals(all.size, all.map { it.key }.toSet().size)
    }

    @Test
    fun theStripKeepsTheOrderItTook() {
        val builder = NavBuilder()
        val first = listOf(thread(1, 1, returned = 10), thread(2, 2, returned = 30), thread(3, 3, returned = 20), thread(4, 3))
        val projects = (1L..4L).map { project(it) }
        val before = builder.build(input(first, projects))
        assertEquals(listOf(2L, 3L, 1L), before.strip)
        val tabs = before.tabs(3)

        val changed = listOf(
            thread(1, 1, returned = 900, state = ThreadState.Approval),
            thread(2, 2, returned = 30, since = 800, state = ThreadState.Working),
            thread(3, 3, returned = 20, unseen = true),
            thread(4, 3, returned = 950, state = ThreadState.Failed),
        )
        val after = builder.build(input(changed, projects))
        assertEquals(before.strip, after.strip)
        assertEquals(tabs, after.tabs(3))

        val arrived = builder.build(input(changed + thread(5, 4, returned = 9_999), projects))
        assertEquals(listOf(2L, 3L, 1L, 4L), arrived.strip)

        val gone = builder.build(input(changed.filter { it.id != 2L } + thread(5, 4, returned = 9_999), projects))
        assertEquals(listOf(3L, 1L, 4L), gone.strip)

        val again = builder.build(input(changed + thread(5, 4, returned = 9_999), projects, order = 1))
        assertEquals(listOf(4L, 3L, 1L, 2L), again.strip)
        assertEquals(again.strip, again.picker.map { it.id })
    }

    @Test
    fun projectsWithoutThreadsFollowByName() {
        val projects = listOf(
            project(1, "v10"), project(2, "v2"), project(3, "Érica"), project(4, "eris"), project(5, "app", "/b/app"),
            project(6, "app", "/a/app"), project(7, "", "/srv/from-path/"), project(8, "busy"), project(9, "v02"),
        )
        val expected = listOf(8L, 5L, 6L, 3L, 4L, 7L, 2L, 9L, 1L)
        repeat(3) { turn ->
            val index = NavBuilder().build(input(listOf(thread(1, 8)), projects.shuffled(java.util.Random(turn.toLong()))))
            assertEquals(expected, index.picker.map { it.id })
            assertEquals("from-path", index.projectName(7))
            assertEquals(setOf(5L, 6L), index.picker.filter { it.sharesName }.map { it.id }.toSet())
            assertEquals("/a/app", index.projects.getValue(6).path)
        }
        assertEquals("Project #77", NavBuilder().build(input(listOf(thread(1, 77)), emptyList())).projectName(77))
    }

    @Test
    fun comparesNumbersInsideNames() {
        val sorted = listOf("a", "a1", "a2", "a02", "a10", "a10b", "a99999999999999999999", "b", "ç")
        for (i in sorted.indices) {
            for (j in sorted.indices) {
                assertEquals("${sorted[i]} ${sorted[j]}", i.compareTo(j), compareNatural(sorted[i], sorted[j]).coerceIn(-1, 1))
            }
        }
    }

    @Test
    fun childrenFollowTheirParent() {
        val threads = arrayOf(
            thread(1, returned = 10),
            thread(2, returned = 50),
            thread(5, returned = 90, openedBy = 1),
            thread(4, returned = 20, openedBy = 1),
            thread(3, returned = 40),
        )
        val index = index(*threads)
        assertEquals(listOf("# Everything else", "1", "- 4", "- 5", "2", "3"), index.listing(1).active.drawn())
        assertEquals(
            listOf(
                Tab(1, nested = false, last = false), Tab(4, nested = true, last = false),
                Tab(5, nested = true, last = true), Tab(2, nested = false, last = false), Tab(3, nested = false, last = false),
            ),
            index.tabs(1),
        )
    }

    @Test
    fun aChildInAnotherSectionStaysThereUnderTheNameOfItsParent() {
        val index = index(
            thread(1, returned = 10),
            thread(2, returned = 20, openedBy = 1, state = ThreadState.Question),
            thread(3, returned = 30, openedBy = 1, state = ThreadState.Working),
            thread(4, returned = 40, openedBy = 1, state = ThreadState.Working),
        )
        assertEquals(
            listOf("# Needs you", "(1)", "- 2", "# Working", "(1)", "- 3", "- 4", "# Everything else", "1"),
            index.all.active.drawn(),
        )
        assertEquals(listOf(1, 0, 2, 1), index.all.counts.toList())
        assertEquals(4, index.all.open)
        assertEquals(4, index.projects.getValue(1).open)
        val keys = index.all.active.map { it.key }
        assertEquals(keys.size, keys.toSet().size)
    }

    @Test
    fun aParentThatCannotBeShownDoesNotHideItsChildren() {
        val index = index(
            thread(1, snoozed = 5),
            thread(2, openedBy = 1),
            thread(3, closed = 5),
            thread(4, openedBy = 3),
            thread(5, openedBy = 999),
            thread(6, openedBy = 6),
            thread(7, openedBy = 8),
            thread(8, openedBy = 7),
            thread(9, project = 2),
            thread(10, openedBy = 9),
            thread(11),
            thread(12, openedBy = 11),
            thread(13, openedBy = 12),
        )
        val rows = index.all.active
        assertEquals(setOf(2L, 4L, 5L, 6L, 7L, 8L, 9L, 10L, 11L, 12L, 13L), rows.threads().toSet())
        assertEquals(11, rows.threads().size)
        assertEquals(listOf("- 12"), rows.drawn().filter { it.startsWith("-") })
        assertTrue(rows.none { it is NavRow.Context })
        assertEquals(10, index.tabs(1).size)
        assertEquals(1, index.tabs(1).count { it.nested })
    }

    @Test
    fun aProjectWithNothingOpenSaysSo() {
        val index = NavBuilder().build(input(listOf(thread(1, closed = 5)), listOf(project(1), project(2))))
        assertEquals(listOf("empty", "Closed 1"), RowList.of(index.listing(1), false, false).drawn())
        assertEquals(listOf("empty"), RowList.of(index.listing(2), false, false).drawn())
        assertEquals(listOf("empty"), RowList.of(index.listing(404), false, false).drawn())
        assertTrue(index.strip.isEmpty())
        assertFalse(index.knows(404))
    }

    @Test
    fun holdsTwoHundredProjectsWithTwoHundredThreadsEach() = runBlocking {
        val input = large()
        val started = System.nanoTime()
        val index = NavBuilder().build(input)
        val built = (System.nanoTime() - started) / 1_000_000
        assertEquals(200, index.strip.size)
        assertEquals(200, index.picker.size)
        assertEquals(40_000, index.threads.size)

        val everything = RowList.of(index.all, snoozedOpen = true, closedOpen = true)
        assertEquals(40_000, everything.threads().size)
        assertEquals(40_000, everything.threads().toSet().size)
        assertEquals(32_000, index.counts.open)
        assertEquals(200, index.counts.waiting)
        assertEquals(4_000, index.all.snoozed.size)
        assertEquals(4_000, index.all.closed.size)
        assertEquals(32_000, index.all.counts.sum())

        val last = index.listing(200)
        assertEquals(160, last.open)
        assertEquals(20, last.closed.size)
        assertEquals("the latest first", 40_000L, last.closed.first().id)
        assertEquals(160, index.tabs(200).size)
        // 39,801 works and its child 39,802 does not, so the child stands in its own section under a label.
        assertTrue(last.active.drawn().windowed(2).any { it == listOf("(39801)", "- 39802") })
        assertTrue(last.active.drawn().windowed(2).any { it == listOf("39806", "- 39807") || it == listOf("(39806)", "- 39807") })

        assertEquals((1L..200L).map { (it - 1) * 200 + 4 }, index.attention.take(200))
        assertTrue(index.attention.drop(200).all { index.threads.getValue(it).attentionTier == 1 })

        val search = ThreadSearch()
        val searched = System.nanoTime()
        val everywhere = search.find(index, null, "AJUSTE numero importacao")
        val found = (System.nanoTime() - searched) / 1_000_000
        assertEquals(40_000, everywhere.count)
        assertEquals(40_000, everywhere.rows.threads().toSet().size)
        assertEquals(listOf(40_000L), search.find(index, null, "ultimo-200").rows.threads())
        assertEquals(listOf(40_000L), search.find(index, 200, "ultimo").rows.threads())
        println("40,000 threads: index in $built ms, first search in $found ms")
    }
}
