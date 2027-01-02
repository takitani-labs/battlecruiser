package com.takitanilabs.battlecruiser.nav

import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlin.coroutines.coroutineContext

@Immutable
data class Found(val query: String, val rows: List<NavRow>, val count: Int)

/** Looks through every thread of a scope. What it folded once it keeps while the thread says the same. */
class ThreadSearch(private val meter: NavMeter = NavMeter()) {
    private class Key(val title: String, val project: String, val account: String, val branch: String?) {
        val folded = Formatter.fold(listOfNotNull(title, project, account, branch).joinToString("\n"))
    }

    private val lock = Mutex()
    private val keys = HashMap<Long, Key>()
    private var host: String? = null

    suspend fun find(index: NavIndex, project: Long?, query: String): Found = lock.withLock {
        meter.filters.incrementAndGet()
        if (host != index.host) {
            keys.clear()
            host = index.host
        }
        val words = Formatter.fold(query).trim()
        val listing = index.listing(project)
        var looked = 0
        suspend fun hit(thread: ThreadInfo): Boolean {
            if (++looked % 512 == 0) coroutineContext.ensureActive()
            return Formatter.matches(words, key(index, thread).folded)
        }

        val open = ArrayList<ThreadInfo>()
        for (thread in listing.ordered) if (hit(thread)) open.add(thread)
        val rows = ArrayList<NavRow>()
        rows.addAll(NavBuilder.arrange(open, NavRow.GROUP_FOUND) { index.parentOf(it) })
        var count = open.size
        for (resting in listOf(listing.snoozed, listing.closed)) {
            var first = true
            for (row in resting) {
                val thread = index.threads[row.id] ?: continue
                if (!hit(thread)) continue
                if (first) rows.add(NavRow.Heading(row.group))
                first = false
                rows.add(row)
                count++
            }
        }
        Found(query, rows, count)
    }

    private fun key(index: NavIndex, thread: ThreadInfo): Key {
        val project = index.projectName(thread.project)
        val account = index.accounts[thread.config.account].orEmpty()
        val branch = thread.branch
        keys[thread.id]?.let {
            if (it.title == thread.title && it.project == project && it.account == account && it.branch == branch) {
                return it
            }
        }
        return Key(thread.title, project, account, branch).also { keys[thread.id] = it }
    }
}

/** The projects of the picker whose name or path has every word. */
fun findProjects(picker: List<ProjectEntry>, query: String): List<ProjectEntry> {
    val words = Formatter.fold(query).trim()
    if (words.isEmpty()) return picker
    return picker.filter { Formatter.matches(words, Formatter.fold("${it.name}\n${it.path}")) }
}
