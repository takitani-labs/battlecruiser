package com.takitanilabs.battlecruiser

import com.takitanilabs.battlecruiser.model.RowsBuilder
import com.takitanilabs.battlecruiser.nav.NavBuilder
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.nav.NavInput
import com.takitanilabs.battlecruiser.nav.RowList
import com.takitanilabs.battlecruiser.nav.Standing
import com.takitanilabs.battlecruiser.nav.ThreadSearch
import com.takitanilabs.battlecruiser.nav.standing
import com.takitanilabs.battlecruiser.nav.threads
import com.takitanilabs.battlecruiser.net.DaemonLink
import com.takitanilabs.battlecruiser.net.LinkState
import com.takitanilabs.battlecruiser.net.PairOutcome
import com.takitanilabs.battlecruiser.net.PairingClient
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.Content
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Reply
import com.takitanilabs.battlecruiser.proto.Shell
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.WireCodec
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

/**
 * Opt-in live interop test against the real Rust `fake-daemon` + `phone-page` preview server.
 * Run with `-Dbattlecruiser.liveUrl=http://127.0.0.1:<port>`. What it looked at is in the output of the test.
 */
class LiveDaemonInteropTest {
    @Test
    fun receivesTheWholeShellAndOpensASampleOfItsConversations() = runBlocking {
        val url = System.getProperty("battlecruiser.liveUrl")
        assumeTrue("Set -Dbattlecruiser.liveUrl to run live Rust daemon interop", !url.isNullOrBlank())

        val http = OkHttpClient()
        val outcome = PairingClient(http).pair(url!!, "live-fake", "2222-2222")
        assertTrue("Expected PairOutcome.Success, got $outcome", outcome is PairOutcome.Success)
        val host = (outcome as PairOutcome.Success).host

        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val link = DaemonLink(http, scope, onConnected = {})
        try {
            link.connect(host)
            withTimeout(10_000L) { link.state.first { it is LinkState.Connected } }
            val watched = withTimeout(30_000L) { link.call(DaemonCall.Watch) }
            val shell = ((watched as? CallResult.Ok)?.value as? Reply.ShellReply)?.shell
            assertTrue("Watch failed: $watched", shell != null)
            val index = projectShell(shell!!)
            openSample(link, shell, index)
        } finally {
            link.disconnect()
            scope.cancel()
        }
    }

    private suspend fun projectShell(shell: Shell): NavIndex {
        assertTrue("Expected accounts from fake-daemon", shell.accounts.isNotEmpty())
        assertEquals("thread IDs", shell.threads.size, shell.threadsById.size)
        assertEquals("project IDs", shell.projects.size, shell.projectsById.size)

        val input = NavInput("live-fake", shell.accountsById, shell.projectsById, shell.threadsById)
        val started = System.nanoTime()
        val index = NavBuilder().build(input)
        val builtMs = (System.nanoTime() - started) / 1_000_000L
        val by = shell.threads.groupingBy { it.standing }.eachCount()

        val everything = RowList.of(index.all, snoozedOpen = true, closedOpen = true).threads()
        assertEquals("every thread is in the list once", shell.threads.map { it.id }.sorted(), everything.sorted())
        assertEquals("every project is in the picker", shell.projectsById.keys, index.picker.map { it.id }.toSet())
        assertEquals(by[Standing.Open] ?: 0, index.counts.open)
        assertEquals(by[Standing.Snoozed] ?: 0, index.all.snoozed.size)
        assertEquals(by[Standing.Closed] ?: 0, index.all.closed.size)
        for (project in index.picker) {
            val rows = RowList.of(index.listing(project.id), snoozedOpen = true, closedOpen = true).threads()
            assertEquals(project.name, shell.threads.filter { it.project == project.id }.map { it.id }.sorted(), rows.sorted())
        }
        val accounts = shell.threads.count { it.config.account !in shell.accountsById }
        assertEquals("threads of an unknown account", 0, accounts)

        val cached = WireCodec.decodeShell(WireCodec.json.parseToJsonElement(WireCodec.encodeShell(shell).toString()))
        assertEquals("the cache keeps the shell as it came", shell, cached)

        val last = index.picker.last()
        val found = ThreadSearch().find(index, null, last.name)
        assertTrue("search for ${last.name}", found.count >= last.open + last.snoozed + last.closed)

        println("projects: ${shell.projects.size} received, ${index.picker.size} in the picker, ${index.strip.size} in the strip")
        println(
            "threads: ${shell.threads.size} received, ${everything.size} classified: " +
                Standing.entries.joinToString { "${by[it] ?: 0} ${it.name.lowercase()}" } + ", 0 left over",
        )
        println("waiting: ${index.counts.waiting}, working: ${index.counts.working}, to go through: ${index.attention.size}")
        println("index built in $builtMs ms")
        return index
    }

    /** The same conversations in every run, and each of them for a reason. */
    private fun sample(shell: Shell, index: NavIndex): Map<String, List<ThreadInfo>> {
        val grid = shell.projects.filter { "/grid/" in it.path }.sortedBy { it.id }
        assertTrue("Start fake-daemon with --project-grid, this one has no generated projects", grid.isNotEmpty())
        assertTrue("The generated projects have no threads", shell.threads.any { it.project == grid.last().id })
        fun of(standing: Standing) = shell.threads.filter { it.standing == standing }.sortedBy { it.id }
        fun ends(threads: List<ThreadInfo>, each: Int) = (threads.take(each) + threads.takeLast(each)).distinct()
        return linkedMapOf(
            "sample world" to SPECIAL.mapNotNull { shell.threadsById[it] },
            "needs you" to index.attention.mapNotNull { shell.threadsById[it] }.filter { it.needsYou }.sortedBy { it.id }.take(10),
            "every state" to shell.threads.sortedBy { it.id }.distinctBy { it.state::class },
            "generated projects at both ends" to (grid.take(3) + grid.takeLast(3)).distinct().flatMap { project ->
                ends(shell.threads.filter { it.project == project.id }.sortedBy { it.id }, 2)
            },
            "snoozed" to ends(of(Standing.Snoozed), 3),
            "closed" to ends(of(Standing.Closed), 5),
        )
    }

    private suspend fun openSample(link: DaemonLink, shell: Shell, index: NavIndex) {
        val sample = sample(shell, index)
        assertEquals("the sample world", SPECIAL, sample.getValue("sample world").map { it.id })
        val threads = sample.values.flatten().distinctBy { it.id }
        var opened = 0
        var closed = 0
        var rows = 0
        val unknown = ArrayList<Long>()
        val failed = ArrayList<String>()
        for (thread in threads) {
            val open = withTimeoutOrNull(20_000L) { link.call(DaemonCall.Open(thread.id)) }
            val transcript = ((open as? CallResult.Ok)?.value as? Reply.Opened)?.transcript
            if (transcript == null) {
                failed.add("open ${thread.id}: ${open ?: "timed out"}")
                continue
            }
            opened++
            unknown.addAll(transcript.page.items.filter { it.content is Content.Unknown }.map { it.id })
            rows += RowsBuilder.build(transcript, shell.accountsById, emptySet(), emptyList(), System.currentTimeMillis()).size
            when (val close = withTimeoutOrNull(5_000L) { link.call(DaemonCall.Close(thread.id)) }) {
                is CallResult.Ok -> closed++
                else -> failed.add("close ${thread.id}: ${close ?: "timed out"}")
            }
        }
        println("conversations: ${threads.size} in the sample (" + sample.entries.joinToString { "${it.value.size} ${it.key}" } + ")")
        println("conversations: $opened opened, $closed closed, $rows rows, ${unknown.size} items of an unknown kind")
        println("conversations: ${shell.threads.size - threads.size} of ${shell.threads.size} threads not opened")
        println("failed calls: ${failed.ifEmpty { "none" }}")
        assertEquals("failed calls", emptyList<String>(), failed)
        assertEquals(threads.size, opened)
        assertEquals(threads.size, closed)
        assertEquals("items of an unknown kind", emptyList<Long>(), unknown)
        assertTrue("Expected projected rows from fake-daemon transcripts", rows > 0)
    }

    private companion object {
        /** An ask, a family, a long history and one that comes in pages: see `fake-daemon/data.rs`. */
        val SPECIAL = listOf(1L, 2L, 3L, 10L, 19L, 22L, 28L, 37L)
    }
}
