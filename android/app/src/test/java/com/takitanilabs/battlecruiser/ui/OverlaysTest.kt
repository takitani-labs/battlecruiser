package com.takitanilabs.battlecruiser.ui

import androidx.lifecycle.SavedStateHandle
import com.takitanilabs.battlecruiser.data.SharedLinkDraft
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.service.ThreadAddress
import com.takitanilabs.battlecruiser.ui.screens.Overlays
import com.takitanilabs.battlecruiser.ui.screens.Request
import com.takitanilabs.battlecruiser.ui.screens.RootSheet
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class OverlaysTest {
    private val draft = SharedLinkDraft(url = "https://a.example", title = "A", note = "read it")

    @Test
    fun aThreadFromOutsideClearsAllOfIt() {
        val saved = SavedStateHandle()
        val over = Overlays(saved)
        over.sheet = RootSheet.Settings
        over.menu = ThreadAddress("desk", 20)
        over.pair("battlecruiser://desk:7447#2222-2222")
        over.picture = Picture("one", 1, 1, 1)
        over.share(draft, fromOutside = true)
        assertTrue(over.cover)
        over.giveWay()
        for (it in listOf(over, Overlays(saved))) {
            assertNull(it.sheet)
            assertNull(it.menu)
            assertNull(it.pairing)
            assertNull(it.link)
            assertFalse(it.cover)
        }
    }

    @Test
    fun onlyWhatAnotherAppHandedOverSurvivesTheProcess() {
        val saved = SavedStateHandle()
        val over = Overlays(saved)
        over.sheet = RootSheet.Switcher
        over.menu = ThreadAddress("desk", 20)
        over.pair("battlecruiser://desk:7447")
        over.share(draft, fromOutside = true)
        val key = over.linkSession

        val next = Overlays(saved)
        assertNull(next.sheet)
        assertNull(next.menu)
        assertEquals("battlecruiser://desk:7447", next.pairing)
        assertEquals(draft, next.link)
        assertEquals("what was typed comes back with it", key, next.linkSession)
        assertNotEquals(over.session, next.session)

        next.pair(null)
        next.share(null)
        assertNull("done is done", Overlays(saved).pairing)
        assertNull(Overlays(saved).link)

        next.share(SharedLinkDraft())
        assertNotEquals(key, next.linkSession)
        assertNull("Add in the inbox is not from outside", Overlays(saved).link)
    }

    /** A rotation makes the page again. The one-time code is used up by then, so the answer must not be lost. */
    @Test
    fun aRequestGoesOnWithoutThePageThatAsked() = runTest {
        val answer = CompletableDeferred<String?>()
        var asked = 0
        val request = Request(backgroundScope)
        request.start { asked++; answer.await() }
        request.start { asked++; "sent again" }
        runCurrent()
        assertEquals(1, asked)
        assertTrue(request.running)
        answer.complete("The code is not right.")
        runCurrent()
        assertFalse(request.running)
        assertEquals("The code is not right.", request.error)

        request.start { null }
        runCurrent()
        assertNull("the next try starts clean", request.error)
    }

    @Test
    fun anAnswerToALinkThatWasLeftDoesNotCloseTheNextOne() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        try {
            val over = Overlays(SavedStateHandle())
            val answer = CompletableDeferred<Unit>()
            over.share(draft)
            over.linkRequest.start {
                answer.await()
                over.share(null)
                null
            }
            runCurrent()
            assertTrue(over.linkRequest.running)
            val next = SharedLinkDraft(url = "https://b.example")
            over.share(next)
            assertFalse(over.linkRequest.running)
            answer.complete(Unit)
            runCurrent()
            assertEquals(next, over.link)

            over.linkRequest.start {
                over.share(null)
                null
            }
            runCurrent()
            assertNull("its own answer closes it", over.link)
            assertFalse(over.linkRequest.running)
        } finally {
            Dispatchers.resetMain()
        }
    }
}
