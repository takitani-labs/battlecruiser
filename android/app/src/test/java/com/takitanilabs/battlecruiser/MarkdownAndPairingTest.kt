package com.takitanilabs.battlecruiser

import com.takitanilabs.battlecruiser.model.MarkdownParser
import com.takitanilabs.battlecruiser.model.MdBlock
import com.takitanilabs.battlecruiser.model.TableAlign
import com.takitanilabs.battlecruiser.net.DaemonLink
import com.takitanilabs.battlecruiser.net.HostConfig
import com.takitanilabs.battlecruiser.net.LinkState
import com.takitanilabs.battlecruiser.net.PairOutcome
import com.takitanilabs.battlecruiser.net.PairingClient
import com.takitanilabs.battlecruiser.net.Push
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.proto.Reply
import com.takitanilabs.battlecruiser.proto.ServerMsg
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import java.net.InetAddress
import okhttp3.OkHttpClient
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MarkdownAndPairingTest {
    @Test
    fun parsesMarkdownTablesTasksCodeAndIncrementalStreaming() {
        val md = """
            # Release Notes
            
            See **fast** `bc-proto` at [repo](https://github.com/takitani-labs/battlecruiser).
            
            - [x] Native Kotlin app
            - [ ] Coffee
            
            | Check | Budget |
            | :--- | ---: |
            | Frame | 5.5ms |
            
            ```kotlin
            val ok = true
            ```
        """.trimIndent()

        val first = MarkdownParser.parseIncremental(null, md)
        assertTrue(first.blocks[0] is MdBlock.Heading)
        val para = first.blocks[1] as MdBlock.Paragraph
        assertTrue(para.runs.any { it.bold && it.text == "fast" })
        assertTrue(para.runs.any { it.code && it.text == "bc-proto" })
        assertTrue(para.runs.any { it.link == "https://github.com/takitani-labs/battlecruiser" && it.linkHost == "github.com" })

        val list = first.blocks[2] as MdBlock.ListBlock
        assertEquals(true, list.items[0].taskChecked)
        assertEquals(false, list.items[1].taskChecked)

        val table = first.blocks[3] as MdBlock.Table
        assertEquals(listOf(TableAlign.Left, TableAlign.Right), table.alignments)
        assertEquals(2, table.rows.size)

        val code = first.blocks[4] as MdBlock.CodeBlock
        assertEquals("kotlin", code.language)
        assertEquals("val ok = true", code.text)

        // Incremental growth reuses early blocks cleanly.
        val second = MarkdownParser.parseIncremental(first, md + "\n\nMore text")
        assertEquals(first.blocks.size + 1, second.blocks.size)
        assertEquals(first.blocks[0], second.blocks[0])
    }

    @Test
    fun parsesQrAndManualTargetsAndRejectsCleartextRemoteHosts() {
        val qr = PairingClient.parseTarget("https://takidesk.tail1234.ts.net:7447/#7KQ2-MX4P")
        assertNotNull(qr)
        assertEquals("https://takidesk.tail1234.ts.net:7447", qr!!.baseUrl)
        assertEquals("takidesk", qr.label)
        assertEquals("7KQ2-MX4P", qr.code)

        val bare = PairingClient.parseTarget("takidesk.tail1234.ts.net", "7kq2mx4p")
        assertEquals("https://takidesk.tail1234.ts.net:7447", bare!!.baseUrl)
        assertEquals("7KQ2-MX4P", bare.code)

        val local = PairingClient.parseTarget("http://127.0.0.1:8080/#2222-2222")
        assertEquals("http://127.0.0.1:8080", local!!.baseUrl)
        assertEquals("2222-2222", local.code)

        // Non-loopback HTTP must be rejected.
        assertNull(PairingClient.parseTarget("http://takidesk.tail1234.ts.net:7447/#7KQ2-MX4P"))
    }

    @Test
    fun pairsAndCompletesWebSocketWatchRoundtripWithMockDaemon() = runBlocking {
        val server = MockWebServer()
        server.start(InetAddress.getByName("127.0.0.1"), 0)
        try {
            val port = server.port
            val baseUrl = "http://127.0.0.1:$port"

            // 1) POST /pair response matching bc-daemon Door::pair
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .addHeader("Set-Cookie", "__Host-battlecruiser-$port=tok_abc; Path=/; HttpOnly; SameSite=Strict")
                    .setBody("sec_xyz"),
            )

            val http = OkHttpClient()
            val pairing = PairingClient(http)
            val outcome = pairing.pair(baseUrl, "local", "7KQ2-MX4P")
            assertTrue("Expected PairOutcome.Success, got $outcome", outcome is PairOutcome.Success)
            val host = (outcome as PairOutcome.Success).host
            assertEquals("__Host-battlecruiser-$port", host.cookieName)
            assertEquals("tok_abc", host.token)
            assertEquals("sec_xyz", host.secret)

            val pairReq = server.takeRequest()
            assertEquals("/pair", pairReq.path)
            assertEquals(baseUrl, pairReq.getHeader("Origin"))
            assertTrue(pairReq.getHeader("User-Agent")!!.contains("Battlecruiser-Android"))
            assertEquals("7KQ2-MX4P", pairReq.body.readUtf8())

            // 2) GET /talk WebSocket upgrade matching bc-daemon Door::talk
            var seenHello: String? = null
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onMessage(webSocket: WebSocket, text: String) {
                            if (text.contains(""""hello"""")) {
                                seenHello = text
                                webSocket.send("""{"welcome":{"proto":${Protocol.PROTO},"build":"test-build"}}""")
                            } else if (text.contains(""""watch"""")) {
                                webSocket.send(
                                    """{"reply":{"id":1,"result":{"Ok":{"shell":{"off":[],"accounts":[],"projects":[],"threads":[]}}}}}""",
                                )
                                webSocket.send("""{"off":["dictation"]}""")
                            }
                        }

                        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                            webSocket.close(1000, null)
                        }
                    },
                ),
            )

            val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
            try {
                val link = DaemonLink(http, scope, onConnected = {})
                link.connect(host)
                val connected = withTimeout(5_000L) {
                    link.state.first { it is LinkState.Connected } as LinkState.Connected
                }
                assertEquals("test-build", connected.daemonBuild)
                assertTrue(seenHello!!.contains(""""secret":"sec_xyz""""))

                val wsReq = server.takeRequest()
                assertEquals("/talk", wsReq.path)
                assertEquals(baseUrl, wsReq.getHeader("Origin"))
                assertEquals("__Host-battlecruiser-$port=tok_abc", wsReq.getHeader("Cookie"))

                val watchRes = withTimeout(5_000L) { link.call(DaemonCall.Watch) }
                assertTrue(watchRes is CallResult.Ok && watchRes.value is Reply.ShellReply)

                val push = withTimeout(5_000L) { link.pushes.first() }
                assertEquals(Push(host, ServerMsg.OffMsg(setOf("dictation"))), push)

                // What is meant for one computer never goes to another.
                assertEquals(CallResult.Disconnected, link.call(DaemonCall.Stop(1, false), "another computer"))
                link.disconnect()
            } finally {
                scope.cancel()
                http.connectionPool.evictAll()
                http.dispatcher.executorService.shutdown()
            }
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun negotiatesDaemonProtocolAndRefusesUnsupportedVersions() = runBlocking {
        val server = MockWebServer()
        server.start(InetAddress.getByName("127.0.0.1"), 0)
        val http = OkHttpClient()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            val port = server.port
            val host = HostConfig(
                id = "h1",
                label = "local",
                baseUrl = "http://127.0.0.1:$port",
                cookieName = "__Host-battlecruiser-$port",
                token = "tok",
                secret = "sec",
                pairedAt = 0L,
            )

            // 1) The daemon accepts its newer version on immediate retry.
            val newer = Protocol.PROTO + 1
            val seenProtos = mutableListOf<String>()
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onMessage(webSocket: WebSocket, text: String) {
                            seenProtos.add(text)
                            webSocket.send("""{"refused":{"proto":$newer,"build":"newer-build","running":0}}""")
                            webSocket.close(1000, null)
                        }
                        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                            webSocket.close(1000, null)
                        }
                    },
                ),
            )
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onMessage(webSocket: WebSocket, text: String) {
                            seenProtos.add(text)
                            webSocket.send("""{"welcome":{"proto":$newer,"build":"newer-build"}}""")
                        }
                        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                            webSocket.close(1000, null)
                        }
                    },
                ),
            )

            val link = DaemonLink(http, scope, onConnected = {})
            link.connect(host)
            val connectedNewer = withTimeout(5_000L) {
                link.state.first { it is LinkState.Connected } as LinkState.Connected
            }
            assertEquals("newer-build", connectedNewer.daemonBuild)
            assertEquals(newer, connectedNewer.daemonProto)
            assertEquals(2, seenProtos.size)
            assertTrue(seenProtos[0].contains(""""proto":${Protocol.PROTO}"""))
            assertTrue(seenProtos[1].contains(""""proto":$newer"""))
            link.disconnect()

            // 2) The daemon accepts the older compatible v38 on immediate retry.
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onMessage(webSocket: WebSocket, text: String) {
                            webSocket.send("""{"refused":{"proto":38,"build":"v38-build","running":0}}""")
                            webSocket.close(1000, null)
                        }
                        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                            webSocket.close(1000, null)
                        }
                    },
                ),
            )
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onMessage(webSocket: WebSocket, text: String) {
                            webSocket.send("""{"welcome":{"proto":38,"build":"v38-build"}}""")
                        }
                        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                            webSocket.close(1000, null)
                        }
                    },
                ),
            )

            link.connect(host)
            val connected38 = withTimeout(5_000L) {
                link.state.first { it is LinkState.Connected } as LinkState.Connected
            }
            assertEquals(38, connected38.daemonProto)
            link.disconnect()

            // 3) Daemon below MIN_PROTO (v37): stops with ProtocolMismatch without retrying.
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onMessage(webSocket: WebSocket, text: String) {
                            webSocket.send("""{"refused":{"proto":37,"build":"too-old","running":0}}""")
                            webSocket.close(1000, null)
                        }
                        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                            webSocket.close(1000, null)
                        }
                    },
                ),
            )

            link.connect(host)
            val mismatch = withTimeout(5_000L) {
                link.state.first { it is LinkState.ProtocolMismatch } as LinkState.ProtocolMismatch
            }
            assertEquals(37, mismatch.daemonProto)
            assertEquals("too-old", mismatch.daemonBuild)
            link.disconnect()

            // 4) Refusing the already-retried version stops instead of looping forever.
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onMessage(webSocket: WebSocket, text: String) {
                            webSocket.send("""{"refused":{"proto":$newer,"build":"loop-build","running":0}}""")
                            webSocket.close(1000, null)
                        }
                        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                            webSocket.close(1000, null)
                        }
                    },
                ),
            )
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onMessage(webSocket: WebSocket, text: String) {
                            webSocket.send("""{"refused":{"proto":$newer,"build":"loop-build","running":0}}""")
                            webSocket.close(1000, null)
                        }
                        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                            webSocket.close(1000, null)
                        }
                    },
                ),
            )

            link.connect(host)
            val loopMismatch = withTimeout(5_000L) {
                link.state.first { it is LinkState.ProtocolMismatch } as LinkState.ProtocolMismatch
            }
            assertEquals(newer, loopMismatch.daemonProto)
            link.disconnect()
        } finally {
            scope.cancel()
            http.connectionPool.evictAll()
            http.dispatcher.executorService.shutdown()
            server.shutdown()
        }
    }
}
