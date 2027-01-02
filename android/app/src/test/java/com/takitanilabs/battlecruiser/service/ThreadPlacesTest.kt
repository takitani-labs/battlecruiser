package com.takitanilabs.battlecruiser.service

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ThreadPlacesTest {
    private val places = ThreadPlaces().apply { filled("desk:7") }
    private val did = ArrayList<String>()

    private fun TestScope.reply(there: Boolean = true) = launch {
        places.clear("desk:7", postAgain = { did.add("again"); there }, cancel = { did.add("cancel") })
    }

    @Test
    fun theOneThatWasRepliedToGoes() = runTest {
        reply()
        places.filled("laptop:7")
        advanceUntilIdle()
        assertEquals(listOf("again", "cancel"), did)
    }

    @Test
    fun nothingIsPostedForOneThatIsGoneAlready() = runTest {
        reply(there = false)
        advanceUntilIdle()
        assertEquals(listOf("again"), did)
    }

    @Test
    fun newsInTheFirstSecondIsLeftAlone() = runTest {
        reply()
        advanceTimeBy(900)
        places.filled("desk:7")
        advanceUntilIdle()
        assertTrue(did.isEmpty())
    }

    @Test
    fun newsBetweenTheTwoStepsIsLeftAlone() = runTest {
        reply()
        advanceTimeBy(1_400)
        assertEquals(listOf("again"), did)
        places.filled("desk:7")
        advanceUntilIdle()
        assertEquals(listOf("again"), did)
    }
}
