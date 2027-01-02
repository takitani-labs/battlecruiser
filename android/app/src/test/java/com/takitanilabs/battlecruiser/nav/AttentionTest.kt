package com.takitanilabs.battlecruiser.nav

import com.takitanilabs.battlecruiser.proto.ThreadState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AttentionTest {
    private val asks = ThreadState.Question

    /** 20 and 18 ask, 9 and 7 have something to read. */
    private val world = index(
        thread(20, state = asks), thread(18, state = asks), thread(9, unseen = true), thread(7, unseen = true), thread(3),
    )

    private fun after(vararg ids: Long): (Long?) -> Long? = { from ->
        threadAfter(ids.indexOfFirst { it == from }, ids.size) { ids[it] }
    }

    private fun Attention.step(index: NavIndex, neighbour: (Long?) -> Long? = { null }): Long? {
        val next = next(index, neighbour) ?: return null
        select(next.id, index, byStep = true)
        return next.id
    }

    @Test
    fun goesThroughWhatAsksAndThenThroughWhatIsToRead() {
        assertEquals(listOf(20L, 18L, 9L, 7L), world.attention)
        val attention = Attention()
        attention.select(9, world, byStep = false)
        assertEquals(listOf(20L, 18L, 9L, 7L, 20L), (1..5).map { attention.step(world) })
    }

    @Test
    fun aPickByHandStartsTheCycleAgain() {
        val attention = Attention()
        attention.select(20, world, byStep = false)
        assertEquals(18L, attention.step(world))
        assertEquals(9L, attention.step(world))
        attention.select(7, world, byStep = false)
        assertEquals(20L, attention.step(world))
        attention.select(3, world, byStep = false)
        assertEquals("one that waits for nothing", 20L, attention.step(world))
    }

    @Test
    fun anAnsweredThreadStartsTheCycleAgain() {
        val attention = Attention()
        attention.select(9, world, byStep = false)
        attention.step(world)
        attention.step(world)
        assertEquals(9L, attention.step(world))
        // 9 was read in the meantime: the next step goes to what asks, not to 7.
        val read = index(thread(20, state = asks), thread(18, state = asks), thread(9), thread(7, unseen = true))
        attention.update(read)
        assertEquals(20L, attention.step(read))

        val demoted = Attention()
        demoted.select(18, world, byStep = false)
        demoted.step(world)
        demoted.select(18, world, byStep = true)
        val answered = index(thread(20, state = asks), thread(18, unseen = true), thread(9, unseen = true))
        demoted.update(answered)
        assertEquals(20L, demoted.step(answered))
    }

    @Test
    fun goesToTheNeighbourWhenNobodyElseWaits() {
        val only = index(thread(4, state = asks), thread(3), thread(2))
        val attention = Attention()
        attention.select(4, only, byStep = false)
        val next = attention.next(only, after(4, 3, 2))
        assertEquals(NextThread(3, attention = false, asks = false), next)
        attention.select(3, only, byStep = true)
        assertTrue(attention.next(only, after(4, 3, 2))!!.let { it.attention && it.asks && it.id == 4L })

        val calm = index(thread(4), thread(3), thread(2))
        attention.select(2, calm, byStep = false)
        assertEquals("around the end", 4L, attention.step(calm, after(4, 3, 2)))
        assertEquals(3L, attention.step(calm, after(4, 3, 2)))
        attention.select(99, calm, byStep = false)
        assertEquals("not in the list", 4L, attention.step(calm, after(4, 3, 2)))
    }

    @Test
    fun hasNowhereToGoWithOneThread() {
        val single = index(thread(4, state = asks))
        val attention = Attention()
        attention.select(4, single, byStep = false)
        assertNull(attention.next(single, after(4)))
        assertNull(attention.next(single, after()))
        attention.select(null, single, byStep = false)
        assertEquals(4L, attention.next(single, after())?.id)
        assertFalse(index(thread(4)).let { calm -> Attention().next(calm, after(4))!!.attention })
    }

    @Test
    fun leavesOutWhatIsPutAway() {
        val index = index(
            thread(1, state = asks, snoozed = 5), thread(2, state = asks, closed = 5), thread(3, unseen = true, snoozed = 5),
            thread(4, unseen = true),
        )
        assertEquals(listOf(4L), index.attention)
        assertEquals(OpenCounts(open = 1), index.counts)
    }
}
