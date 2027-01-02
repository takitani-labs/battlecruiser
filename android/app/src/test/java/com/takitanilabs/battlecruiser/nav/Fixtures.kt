package com.takitanilabs.battlecruiser.nav

import com.takitanilabs.battlecruiser.proto.Account
import com.takitanilabs.battlecruiser.proto.Config
import com.takitanilabs.battlecruiser.proto.Project
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState
import com.takitanilabs.battlecruiser.proto.Worktree

internal fun thread(
    id: Long,
    project: Long = 1,
    state: ThreadState = ThreadState.Idle,
    unseen: Boolean = false,
    returned: Long = id,
    since: Long = returned,
    title: String = "Thread $id",
    openedBy: Long? = null,
    snoozed: Long? = null,
    closed: Long? = null,
    account: Long = 1,
    branch: String? = null,
) = ThreadInfo(
    id = id,
    project = project,
    title = title,
    config = Config(account = account),
    state = state,
    since = since,
    returned = returned,
    unseen = unseen,
    worktree = branch?.let { Worktree(branch = it) },
    snoozed = snoozed,
    closed = closed,
    openedBy = openedBy,
)

internal fun project(id: Long, name: String = "Project $id", path: String = "/code/$id") = Project(id, path, name)

internal val claude = Account(1, "claude", "Claude", "work")

internal fun input(
    threads: List<ThreadInfo>,
    projects: List<Project> = threads.map { it.project }.distinct().map { project(it) },
    accounts: List<Account> = listOf(claude),
    host: String? = "desk",
    order: Int = 0,
    ready: Boolean = true,
) = NavInput(
    host = host,
    accounts = accounts.associateBy { it.id },
    projects = projects.associateBy { it.id },
    threads = threads.associateBy { it.id },
    ready = ready,
    order = order,
)

internal fun index(vararg threads: ThreadInfo): NavIndex = NavBuilder().build(input(threads.toList()))

internal fun List<NavRow>.threads(): List<Long> = mapNotNull { (it as? NavRow.Thread)?.id }

/** The open threads of a list by the section that they are in. */
internal fun List<NavRow>.sections(): Map<Section, List<Long>> {
    val found = LinkedHashMap<Section, MutableList<Long>>()
    for (row in this) {
        when (row) {
            is NavRow.Heading -> found[Section.entries[row.group]] = ArrayList()
            is NavRow.Thread -> found.getValue(Section.entries[row.group]).add(row.id)
            else -> {}
        }
    }
    return found
}

/** Short enough to compare: `# Needs you`, `7`, `- 8` for a nested one, `(7)` for the label of a parent elsewhere. */
internal fun List<NavRow>.drawn(): List<String> = map { row ->
    when (row) {
        is NavRow.Heading -> if (row.group < Section.entries.size) "# ${Section.entries[row.group].title}" else "# ${row.group}"
        is NavRow.Context -> "(${row.parent})"
        is NavRow.Thread -> if (row.nested) "- ${row.id}" else "${row.id}"
        is NavRow.Disclosure -> "${row.standing} ${row.count}"
        NavRow.Empty -> "empty"
    }
}

internal class MapMemory : NavMemory {
    val projects = HashMap<String, Long>()
    val last = HashMap<Pair<String, Long>, Long>()

    override fun project(host: String): Long? = projects[host]
    override fun keepProject(host: String, project: Long?) {
        if (project == null) projects.remove(host) else projects[host] = project
    }
    override fun lastThread(host: String, project: Long): Long? = last[host to project]
    override fun keepLastThread(host: String, project: Long, thread: Long) {
        last[host to project] = thread
    }
    override fun forget(host: String) {
        projects.remove(host)
        last.keys.removeAll { it.first == host }
    }
}

/** 200 projects with 200 threads each: every tenth is put away, every fifth has children, a few ask for something. */
internal fun large(projects: Int = 200, each: Int = 200): NavInput {
    val threads = ArrayList<ThreadInfo>(projects * each)
    for (p in 1L..projects) {
        for (n in 0L until each) {
            val id = (p - 1) * each + n + 1
            threads.add(
                thread(
                    id = id,
                    project = p,
                    title = "Ajuste número $n da importação",
                    returned = 1_000_000L - id,
                    since = 1_000_000L - id,
                    state = when {
                        n == 3L -> ThreadState.Approval
                        n % 7 == 0L -> ThreadState.Working
                        else -> ThreadState.Idle
                    },
                    unseen = n % 11 == 5L,
                    openedBy = if (n % 5 == 1L) id - 1 else null,
                    snoozed = if (n % 10 == 8L) 500L + id else null,
                    closed = if (n % 10 == 9L) 700L + id else null,
                    branch = if (n == each - 1L) "fix/último-$p" else null,
                ),
            )
        }
    }
    return input(threads, (1L..projects).map { project(it, "Repositório $it", "/srv/código/$it") })
}
