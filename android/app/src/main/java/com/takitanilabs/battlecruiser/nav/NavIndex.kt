package com.takitanilabs.battlecruiser.nav

import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.proto.Account
import com.takitanilabs.battlecruiser.proto.Project
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState
import java.util.concurrent.atomic.AtomicInteger

/** What a list shows. `key` stays the same while the row stays in its `group`. */
@Immutable
sealed interface NavRow {
    val key: Long
    val group: Int

    @Immutable
    data class Heading(override val group: Int) : NavRow {
        override val key: Long get() = -1L - group
    }

    /** The title of a parent that has its own row in another section, above the threads that its agent opened. */
    @Immutable
    data class Context(val parent: Long, override val group: Int) : NavRow {
        override val key: Long get() = (parent shl 4) or (group + 1L)
    }

    @Immutable
    data class Thread(
        val id: Long,
        override val group: Int,
        val nested: Boolean = false,
        val last: Boolean = false,
    ) : NavRow {
        override val key: Long get() = id shl 4
    }

    /** Opens and closes the rows after it. */
    @Immutable
    data class Disclosure(val standing: Standing, val count: Int, val open: Boolean) : NavRow {
        override val group: Int get() = groupOf(standing)
        override val key: Long get() = -101L - group
    }

    /** Stands where the threads would be when there are none. */
    @Immutable
    data object Empty : NavRow {
        override val group: Int get() = GROUP_EMPTY
        override val key: Long get() = -201L
    }

    companion object {
        const val GROUP_EMPTY = -1
        const val GROUP_SNOOZED = 4
        const val GROUP_CLOSED = 5
        const val GROUP_FOUND = 6

        fun groupOf(standing: Standing): Int = when (standing) {
            Standing.Open -> GROUP_FOUND
            Standing.Snoozed -> GROUP_SNOOZED
            Standing.Closed -> GROUP_CLOSED
        }
    }
}

@Immutable
data class ProjectEntry(
    val id: Long,
    val name: String,
    val path: String,
    /** Another project has the same name, so only the path tells them apart. */
    val sharesName: Boolean = false,
    val open: Int = 0,
    val waiting: Int = 0,
    val snoozed: Int = 0,
    val closed: Int = 0,
)

@Immutable
data class OpenCounts(val open: Int = 0, val waiting: Int = 0, val working: Int = 0)

/** The threads of one project, or of all of them. */
@Immutable
class Listing(
    val active: List<NavRow>,
    val snoozed: List<NavRow.Thread>,
    val closed: List<NavRow.Thread>,
    /** By [Section]. Labels above nested threads do not count. */
    val counts: IntArray,
    /** Open threads as `Thread::order` has them, for a search. */
    internal val ordered: List<ThreadInfo>,
) {
    val open: Int get() = ordered.size

    companion object {
        val Empty = Listing(emptyList(), emptyList(), emptyList(), IntArray(Section.entries.size), emptyList())
    }
}

/** One thread of a project's row of tabs. */
@Immutable
data class Tab(val id: Long, val nested: Boolean, val last: Boolean)

/** Everything the lists, strips and counts of one computer show, made from metadata alone. */
@Immutable
class NavIndex(
    val host: String?,
    val threads: Map<Long, ThreadInfo>,
    val projects: Map<Long, ProjectEntry>,
    /** Projects with an open thread, in the order that was taken. */
    val strip: List<Long>,
    /** Every project: those of the strip first. */
    val picker: List<ProjectEntry>,
    val all: Listing,
    private val listings: Map<Long, Listing>,
    private val tabs: Map<Long, List<Tab>>,
    val attention: List<Long>,
    val counts: OpenCounts,
    val accounts: Map<Long, String>,
    val engines: Map<Long, String>,
    val ready: Boolean,
) {
    fun listing(project: Long?): Listing = if (project == null) all else listings[project] ?: Listing.Empty
    fun tabs(project: Long): List<Tab> = tabs[project].orEmpty()
    fun projectName(id: Long): String = projects[id]?.name ?: "Project #$id"

    /** If the computer still knows it, or has a thread of it whose project is on its way. */
    fun knows(project: Long): Boolean = project in projects

    /** The thread whose agent opened this one, while both are shown together. */
    fun parentOf(thread: ThreadInfo): ThreadInfo? = openParent(threads, thread)

    companion object {
        fun empty(host: String?) = NavIndex(
            host, emptyMap(), emptyMap(), emptyList(), emptyList(), Listing.Empty, emptyMap(), emptyMap(),
            emptyList(), OpenCounts(), emptyMap(), emptyMap(), ready = false,
        )
    }
}

/** The metadata that the lists depend on. Two are equal only when they are the same objects, so comparing is free. */
class NavInput(
    val host: String?,
    val accounts: Map<Long, Account>,
    val projects: Map<Long, Project>,
    val threads: Map<Long, ThreadInfo>,
    /** False until a shell was there, from the cache or from the computer. */
    val ready: Boolean = true,
    /** The order of the strip is taken again when this changes, and stays as it is until then. */
    val order: Int = 0,
) {
    override fun equals(other: Any?): Boolean = other is NavInput && host == other.host && ready == other.ready &&
        order == other.order &&
        accounts === other.accounts && projects === other.projects && threads === other.threads

    override fun hashCode(): Int = System.identityHashCode(threads)
}

/** How often each kind of work was done, so that a test can say what must not cause it. */
class NavMeter {
    val builds = AtomicInteger()
    val sorts = AtomicInteger()
    val groups = AtomicInteger()
    val filters = AtomicInteger()
    val counts = AtomicInteger()

    fun snapshot(): List<Int> = listOf(builds, sorts, groups, filters, counts).map { it.get() }
}

internal fun openParent(threads: Map<Long, ThreadInfo>, thread: ThreadInfo): ThreadInfo? {
    val by = threads[thread.openedBy ?: return null] ?: return null
    return by.takeIf { it.isOpen && it.openedBy == null && it.project == thread.project }
}

/** Keeps the order of the strip from one build to the next, so each computer in use has one of these. */
class NavBuilder(private val meter: NavMeter = NavMeter()) {
    private var host: String? = null
    private var order: Int? = null
    private var taken: List<Long> = emptyList()

    private class Tally {
        var open = 0
        var waiting = 0
        var snoozed = 0
        var closed = 0
        var last = Long.MIN_VALUE
        val active = ArrayList<ThreadInfo>()
        val resting = Array(2) { ArrayList<NavRow.Thread>() }
    }

    fun build(input: NavInput): NavIndex {
        meter.builds.incrementAndGet()
        val fresh = order != input.order || host != input.host
        order = input.order
        host = input.host

        val open = ArrayList<ThreadInfo>()
        val snoozed = ArrayList<ThreadInfo>()
        val closed = ArrayList<ThreadInfo>()
        for (thread in input.threads.values) {
            when (thread.standing) {
                Standing.Open -> open
                Standing.Snoozed -> snoozed
                Standing.Closed -> closed
            }.add(thread)
        }
        meter.sorts.incrementAndGet()
        open.sortWith(recency)
        snoozed.sortWith(Formatter.threadOrder)
        closed.sortWith(Formatter.threadOrder)

        meter.counts.incrementAndGet()
        val tallies = LinkedHashMap<Long, Tally>()
        for (id in input.projects.keys) tallies[id] = Tally()
        fun tally(thread: ThreadInfo) = tallies.getOrPut(thread.project) { Tally() }
        var waiting = 0
        var working = 0
        for (thread in open) {
            val of = tally(thread)
            of.open++
            of.active.add(thread)
            of.last = maxOf(of.last, thread.returned, thread.since)
            if (thread.needsYou) {
                of.waiting++
                waiting++
            }
            if (thread.state is ThreadState.Working) working++
        }
        val snoozedRows = snoozed.map { thread ->
            NavRow.Thread(thread.id, NavRow.GROUP_SNOOZED).also {
                tally(thread).apply { this.snoozed++ }.resting[0].add(it)
            }
        }
        val closedRows = closed.map { thread ->
            NavRow.Thread(thread.id, NavRow.GROUP_CLOSED).also {
                tally(thread).apply { this.closed++ }.resting[1].add(it)
            }
        }

        val names = tallies.keys.associateWith { nameOf(it, input.projects[it]) }
        val folded = names.mapValues { Formatter.fold(it.value) }
        val sameName = folded.values.groupingBy { it }.eachCount()
        val entries = tallies.mapValues { (id, of) ->
            ProjectEntry(
                id = id,
                name = names.getValue(id),
                path = input.projects[id]?.path.orEmpty(),
                sharesName = sameName.getValue(folded.getValue(id)) > 1,
                open = of.open,
                waiting = of.waiting,
                snoozed = of.snoozed,
                closed = of.closed,
            )
        }
        val byName = Comparator<Long> { a, b ->
            compareNatural(folded.getValue(a), folded.getValue(b)).takeIf { it != 0 } ?: a.compareTo(b)
        }
        val byActivity = compareByDescending<Long> { tallies.getValue(it).last }.then(byName)
        taken = if (fresh) {
            tallies.keys.filter { tallies.getValue(it).open > 0 }.sortedWith(byActivity)
        } else {
            val kept = taken.filter { (tallies[it]?.open ?: 0) > 0 }
            val known = kept.toHashSet()
            kept + tallies.keys.filter { it !in known && tallies.getValue(it).open > 0 }.sortedWith(byActivity)
        }
        val quiet = tallies.keys.filter { tallies.getValue(it).open == 0 }.sortedWith(byName)

        meter.groups.incrementAndGet()
        val parent = { thread: ThreadInfo -> openParent(input.threads, thread) }
        val all = listing(open, snoozedRows, closedRows, parent)
        val listings = tallies.mapValues { (_, of) -> listing(of.active, of.resting[0], of.resting[1], parent) }
        val tabs = tallies.filterValues { it.open > 0 }.mapValues { (_, of) ->
            arrange(of.active.sortedBy { it.id }, 0, parent).filterIsInstance<NavRow.Thread>()
                .map { Tab(it.id, it.nested, it.last) }
        }

        val accountName = Formatter.accountNames(input.accounts)
        return NavIndex(
            host = input.host,
            threads = input.threads,
            projects = entries,
            strip = taken,
            picker = (taken + quiet).map { entries.getValue(it) },
            all = all,
            listings = listings,
            tabs = tabs,
            attention = open.filter { it.attentionTier == 0 }.map { it.id } +
                open.filter { it.attentionTier == 1 }.map { it.id },
            counts = OpenCounts(open.size, waiting, working),
            accounts = input.accounts.keys.associateWith(accountName),
            engines = input.accounts.mapValues { it.value.engine },
            ready = input.ready,
        )
    }

    private fun listing(
        open: List<ThreadInfo>,
        snoozed: List<NavRow.Thread>,
        closed: List<NavRow.Thread>,
        parent: (ThreadInfo) -> ThreadInfo?,
    ): Listing {
        if (open.isEmpty() && snoozed.isEmpty() && closed.isEmpty()) return Listing.Empty
        val parts = Array(Section.entries.size) { ArrayList<ThreadInfo>() }
        for (thread in open) parts[thread.section.ordinal].add(thread)
        val rows = ArrayList<NavRow>(open.size + parts.size)
        for (section in Section.entries) {
            val part = parts[section.ordinal]
            if (part.isEmpty()) continue
            rows.add(NavRow.Heading(section.ordinal))
            rows.addAll(arrange(part, section.ordinal, parent))
        }
        val waiting = parts[Section.NeedsYou.ordinal]
        val ordered = if (waiting.isEmpty()) open else waiting + open.filterNot { it.needsYou }
        return Listing(rows, snoozed, closed, IntArray(parts.size) { parts[it].size }, ordered)
    }

    private fun nameOf(id: Long, project: Project?): String {
        val name = project?.name?.trim().orEmpty()
        if (name.isNotEmpty()) return name
        val last = project?.path?.trimEnd('/')?.substringAfterLast('/')?.trim().orEmpty()
        return last.ifEmpty { "Project #$id" }
    }

    companion object {
        val recency: Comparator<ThreadInfo> = Comparator { a, b ->
            val order = b.returned.compareTo(a.returned)
            if (order != 0) order else b.id.compareTo(a.id)
        }

        /** A family stands where the first of its threads was: the parent, then those its agent opened by age. */
        fun arrange(
            threads: List<ThreadInfo>,
            group: Int,
            parent: (ThreadInfo) -> ThreadInfo?,
        ): List<NavRow> {
            if (threads.none { it.openedBy != null }) return threads.map { NavRow.Thread(it.id, group) }
            val here = threads.mapTo(HashSet(threads.size * 2)) { it.id }
            val heads = LinkedHashSet<Long>()
            val under = HashMap<Long, ArrayList<Long>>()
            for (thread in threads) {
                val by = parent(thread)
                if (by == null) {
                    heads.add(thread.id)
                } else {
                    heads.add(by.id)
                    under.getOrPut(by.id) { ArrayList() }.add(thread.id)
                }
            }
            val rows = ArrayList<NavRow>(threads.size + 4)
            for (head in heads) {
                rows.add(if (head in here) NavRow.Thread(head, group) else NavRow.Context(head, group))
                val nested = under[head] ?: continue
                nested.sort()
                for (id in nested) rows.add(NavRow.Thread(id, group, nested = true, last = id == nested.last()))
            }
            return rows
        }
    }
}
