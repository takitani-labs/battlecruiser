package com.takitanilabs.battlecruiser.ui.screens

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.takitanilabs.battlecruiser.data.SharedLinkDraft
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.service.ThreadAddress
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlin.random.Random

enum class RootSheet { Settings, Notifications, Computers, Projects, Switcher, UnsavedLinks }

/** Something that a page asked the computer for. It goes on, and keeps its answer, when a rotation makes the page again. */
@Stable
class Request(private val scope: CoroutineScope) {
    private var job: Job? = null

    var running by mutableStateOf(false)
        private set

    var error by mutableStateOf<String?>(null)

    /** `ask` says why it failed, or null. One at a time. */
    fun start(ask: suspend () -> String?) {
        if (running) return
        running = true
        error = null
        job = scope.launch {
            error = ask()
            running = false
        }
    }

    /** The page was left. Nobody waits for the answer any more. */
    fun drop() {
        job?.cancel()
        running = false
        error = null
    }
}

/**
 * What lies over the pages. It goes through a rotation and ends with the activity. A pairing and a link to save also
 * survive the end of the process when another app handed them over, because it will not do so again.
 */
class Overlays(private val saved: SavedStateHandle) : ViewModel() {
    var sheet by mutableStateOf<RootSheet?>(null)

    /** With its computer, because the next one has a thread of the same number. */
    var menu by mutableStateOf<ThreadAddress?>(null)

    /** One of the open conversation, in full. */
    var picture by mutableStateOf<Picture?>(null)

    /** Where to pair, and empty before anybody said where. Null while nobody wants to pair. */
    var pairing by mutableStateOf(saved.get<String>(PAIRING))
        private set

    var link by mutableStateOf(saved.get<ArrayList<String>>(LINK)?.let { (url, title, note) -> SharedLinkDraft(url, title, note) })
        private set

    val pairRequest = Request(viewModelScope)
    val linkRequest = Request(viewModelScope)
    val retryRequest = Request(viewModelScope)

    /** Part of the keys under which Compose saves a sheet, so that one of an ended process does not come back in it. */
    val session: Int = Random.nextInt()

    /** The same for the sheet of a link, which does come back when another app handed it over. */
    val linkSession: Int get() = if (LINK in saved) 0 else session

    /** The conversation cannot be read now. */
    val cover: Boolean get() = sheet != null || menu != null || picture != null || pairing != null || link != null

    fun pair(where: String?) {
        pairRequest.drop()
        pairing = where
        saved[PAIRING] = where
    }

    fun share(draft: SharedLinkDraft?, fromOutside: Boolean = false) {
        linkRequest.drop()
        link = draft
        if (draft != null && fromOutside) {
            saved[LINK] = arrayListOf(draft.url, draft.title, draft.note)
        } else {
            saved.remove<ArrayList<String>>(LINK)
        }
    }

    /** Something from outside is what the person wants to see now. */
    fun giveWay() {
        sheet = null
        menu = null
        picture = null
        retryRequest.drop()
        pair(null)
        share(null)
    }

    private companion object {
        const val PAIRING = "pairing"
        const val LINK = "link"
    }
}
