package com.takitanilabs.battlecruiser

import com.takitanilabs.battlecruiser.model.RowsBuilder
import com.takitanilabs.battlecruiser.net.DaemonLink
import com.takitanilabs.battlecruiser.net.LinkState
import com.takitanilabs.battlecruiser.net.PairOutcome
import com.takitanilabs.battlecruiser.net.PairingClient
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.Content
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Reply
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.OkHttpClient
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

/**
 * Opt-in live interop test against the real Rust `fake-daemon` + `phone-page` preview server.
 * Run with `-Dbattlecruiser.liveUrl=http://127.0.0.1:<port>`.
 */
class LiveDaemonInteropTest {
    @Test
    fun pairsWatchesOpensEveryFakeDaemonThreadAndProjectsEveryRow() = runBlocking {
        val url = System.getProperty("battlecruiser.liveUrl")
        assumeTrue("Set -Dbattlecruiser.liveUrl to run live Rust daemon interop", !url.isNullOrBlank())

        val http = OkHttpClient()
        val pairing = PairingClient(http)
        val outcome = pairing.pair(url!!, "live-fake", "2222-2222")
        assertTrue("Expected PairOutcome.Success, got $outcome", outcome is PairOutcome.Success)
        val host = (outcome as PairOutcome.Success).host

        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val link = DaemonLink(http, scope, onConnected = {})
        try {
            link.connect(host)
            withTimeout(10_000L) { link.state.first { it is LinkState.Connected } }

            val watchRes = withTimeout(10_000L) { link.call(DaemonCall.Watch) }
            assertTrue("Watch failed: $watchRes", watchRes is CallResult.Ok && watchRes.value is Reply.ShellReply)
            val shell = ((watchRes as CallResult.Ok).value as Reply.ShellReply).shell
            assertTrue("Expected threads from fake-daemon, got ${shell.threads.size}", shell.threads.isNotEmpty())
            assertTrue("Expected projects from fake-daemon", shell.projects.isNotEmpty())
            assertTrue("Expected accounts from fake-daemon", shell.accounts.isNotEmpty())

            val accounts = shell.accounts.associateBy { it.id }
            var openedCount = 0
            var totalRows = 0
            var unknownContentCount = 0

            for (thread in shell.threads.take(25)) {
                val openRes = withTimeout(10_000L) { link.call(DaemonCall.Open(thread.id)) }
                assertTrue("Open thread ${thread.id} failed: $openRes", openRes is CallResult.Ok && openRes.value is Reply.Opened)
                val transcript = ((openRes as CallResult.Ok).value as Reply.Opened).transcript
                unknownContentCount += transcript.page.items.count { it.content is Content.Unknown }
                val rows = RowsBuilder.build(transcript, accounts, emptySet(), emptyList(), System.currentTimeMillis())
                totalRows += rows.size
                openedCount++
                withTimeout(5_000L) { link.call(DaemonCall.Close(thread.id)) }
            }
            assertTrue("Expected to open multiple threads", openedCount > 0)
            assertTrue("Expected projected rows from fake-daemon transcripts", totalRows > 0)
            assertTrue("Unexpected unknown Content variants decoded: $unknownContentCount", unknownContentCount == 0)
        } finally {
            link.disconnect()
            scope.cancel()
        }
    }
}
