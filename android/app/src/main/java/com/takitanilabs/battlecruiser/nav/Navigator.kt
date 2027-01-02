package com.takitanilabs.battlecruiser.nav

import androidx.compose.runtime.Immutable
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What the person left open on Home, for each project of each computer. */
@Immutable
data class HomeState(
    val query: String = "",
    val snoozedOpen: Boolean = false,
    val closedOpen: Boolean = false,
)

/** Where the strip was left, and for which selection and order it was brought into view last. */
@Immutable
data class StripPlace(val position: ListPosition, val shown: Any?)

@Immutable
data class Home(val host: String?, val project: Long?, val state: HomeState)

/**
 * Knows where the person is and what the lists show there. It gets metadata only, so nothing that happens in a
 * transcript reaches it. All of it is called on the UI thread; indexes and searches are made on `work`.
 */
class Navigator(
    private val scope: CoroutineScope,
    private val work: CoroutineDispatcher,
    private val memory: NavMemory,
    val meter: NavMeter = NavMeter(),
) {
    private data class Place(val host: String?, val project: Long?)

    private val _index = MutableStateFlow(NavIndex.empty(null))
    val index: StateFlow<NavIndex> = _index.asStateFlow()

    private val _home = MutableStateFlow(Home(null, null, HomeState()))
    val home: StateFlow<Home> = _home.asStateFlow()

    /** A thread whose row Home has to bring into view. */
    private val _reveal = MutableStateFlow<Long?>(null)
    val reveal: StateFlow<Long?> = _reveal.asStateFlow()

    /** Counts the searches that ended, for what depends on their results. */
    private val _searches = MutableStateFlow(0)
    val searches: StateFlow<Int> = _searches.asStateFlow()

    private val builder = NavBuilder(meter)
    private val search = ThreadSearch(meter)
    private val attention = Attention()
    private val states = HashMap<Place, HomeState>()
    private val anchors = HashMap<Place, Anchor>()
    private val foundAnchors = HashMap<Place, Pair<String, Anchor>>()
    private val listed = HashMap<Place, Found>()
    private val strips = HashMap<String?, StripPlace>()

    fun follow(source: Flow<NavInput>): Job = scope.launch {
        source.distinctUntilChanged().conflate().collect { input ->
            val next = withContext(work) { builder.build(input) }
            // Another computer may have been chosen in the meantime.
            if (next.host == _home.value.host) {
                _index.value = next
                attention.update(next)
            }
        }
    }

    /** The same computer again, after a new pairing, keeps its list and its place. Nothing of it is open then either. */
    fun showHost(host: String?) {
        val same = host != null && host == _home.value.host
        if (!same) _index.value = NavIndex.empty(host)
        _reveal.value = null
        attention.select(null, _index.value, byStep = false)
        if (!same) go(Place(host, host?.let(memory::project)))
    }

    fun selectProject(project: Long?) {
        val host = _home.value.host
        if (_home.value.project == project) return
        host?.let { memory.keepProject(it, project) }
        go(Place(host, project))
    }

    /** The computer answered with all it has, so a project that is not in there is gone. */
    fun reconcile(known: (Long) -> Boolean) {
        val project = _home.value.project ?: return
        if (!known(project)) selectProject(null)
    }

    fun homeState(project: Long?): HomeState = states[Place(_home.value.host, project)] ?: HomeState()

    fun changeHome(change: (HomeState) -> HomeState) {
        val home = _home.value
        val next = change(home.state)
        if (next == home.state) return
        states[Place(home.host, home.project)] = next
        _home.value = home.copy(state = next)
    }

    /** Looks for the same words in all projects. */
    fun searchAll() {
        val query = _home.value.state.query
        selectProject(null)
        changeHome { it.copy(query = query) }
    }

    private fun go(place: Place) {
        _home.value = Home(place.host, place.project, states[place] ?: HomeState())
    }

    /** Shows the project of a thread without a search, with the row of the thread in view. */
    fun revealThread(project: Long, thread: Long) {
        selectProject(project)
        changeHome { it.copy(query = "") }
        _reveal.value = thread
    }

    /**
     * The row to bring into view now. The wish stays until the index knows the thread, which may be newer than the
     * index, and goes when the thread has no row among these.
     */
    fun takeReveal(index: NavIndex, rows: RowList): Int? {
        val thread = _reveal.value ?: return null
        if (!index.ready || thread !in index.threads) return null
        _reveal.value = null
        return rows.indexOfThread(thread).takeIf { it >= 0 }
    }

    /** Where the list of a project was left. The results of a search have a place of their own. */
    fun anchor(project: Long?, query: String = ""): Anchor? {
        val place = Place(_home.value.host, project)
        return if (query.isBlank()) anchors[place] else foundAnchors[place]?.takeIf { it.first == query }?.second
    }

    fun keepAnchor(host: String?, project: Long?, anchor: Anchor, query: String = "") {
        val place = Place(host, project)
        if (query.isBlank()) anchors[place] = anchor else foundAnchors[place] = query to anchor
    }

    fun stripPlace(): StripPlace = strips[_home.value.host] ?: StripPlace(ListPosition.Top, null)

    fun keepStripPlace(host: String?, place: StripPlace) {
        strips[host] = place
    }

    suspend fun find(index: NavIndex, project: Long?, query: String): Found =
        withContext(work) { search.find(index, project, query) }

    /** What the search of Home found last, which the next thread is taken from while the tabs are off. */
    fun keepFound(host: String?, project: Long?, found: Found?) {
        val place = Place(host, project)
        val before = if (found == null) listed.remove(place) else listed.put(place, found)
        if (before !== found) _searches.value++
    }

    fun found(project: Long?): Found? = listed[Place(_home.value.host, project)]

    fun opened(thread: Long?, project: Long?, byStep: Boolean = false) {
        attention.select(thread, _index.value, byStep)
        val host = _home.value.host ?: return
        if (thread == null || project == null) return
        if (memory.lastThread(host, project) != thread) memory.keepLastThread(host, project, thread)
    }

    /** The thread to go on with in a project, while it is still one of its open ones. */
    fun lastThread(index: NavIndex, project: Long?): Long? {
        val id = memory.lastThread(index.host ?: return null, project ?: return null) ?: return null
        return id.takeIf { index.threads[it]?.let { thread -> thread.isOpen && thread.project == project } == true }
    }

    fun next(current: Long?, tabs: Boolean): NextThread? {
        val index = _index.value
        return attention.next(index) { from ->
            val project = index.threads[current]?.project
            if (tabs && project != null) {
                val row = index.tabs(project)
                threadAfter(row.indexOfFirst { it.id == from }, row.size) { row[it].id }
            } else {
                afterOnHome(index, from)
            }
        }
    }

    private fun afterOnHome(index: NavIndex, from: Long?): Long? {
        val home = _home.value
        val rows = if (home.state.query.isBlank()) index.listing(home.project).active else found(home.project)?.rows.orEmpty()
        return threadAfter(rows.indexOfFirst { it is NavRow.Thread && it.id == from }, rows.size) { at ->
            val row = rows[at]
            if (row is NavRow.Thread && index.threads[row.id]?.isOpen == true) row.id else null
        }
    }

    fun forget(host: String) {
        memory.forget(host)
        states.keys.removeAll { it.host == host }
        anchors.keys.removeAll { it.host == host }
        foundAnchors.keys.removeAll { it.host == host }
        listed.keys.removeAll { it.host == host }
        strips.remove(host)
    }
}
