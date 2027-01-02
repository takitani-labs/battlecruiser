package com.takitanilabs.battlecruiser.net

import com.takitanilabs.battlecruiser.data.InlineReply
import com.takitanilabs.battlecruiser.data.LinkQueueStore
import com.takitanilabs.battlecruiser.data.PerComputer
import com.takitanilabs.battlecruiser.data.QueuedLink
import com.takitanilabs.battlecruiser.data.WritingStore
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Prompt
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.proto.ServerMsg
import java.io.File
import java.net.InetAddress
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.OkHttpClient
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** With the real pairing and the real connection. Only the vault is left out, which needs the keystore of Android. */
class PairAgainTest {
    @get:Rule
    val tmp = TemporaryFolder()

    /** Hands out new credentials with each pairing and lets only the newest ones in. */
    private class Computer : Dispatcher() {
        val server = MockWebServer().also { it.dispatcher = this }
        val calls = CopyOnWriteArrayList<Pair<String, JsonObject>>()
        private val open = CopyOnWriteArrayList<WebSocket>()
        private var pairings = 0

        @Volatile private var valid = ""

        @Volatile var silent = false

        /** Of the one thread that has any in these tests. */
        private var draft = """{"prompt":{"text":"","pictures":[]}}"""

        fun start() = server.start(InetAddress.getByName("127.0.0.1"), 0)

        val url get() = "http://127.0.0.1:${server.port}"

        fun sent(name: String) = calls.filter { it.first == name }.map { it.second }

        /** The phone was taken off the list on the computer. */
        fun forgetThePhone() {
            valid = ""
            open.forEach { it.close(Protocol.WRONG_SECRET_CODE, null) }
            open.clear()
        }

        override fun dispatch(request: RecordedRequest): MockResponse {
            if (request.path == "/pair") {
                valid = "${++pairings}"
                return MockResponse().addHeader("Set-Cookie", "bc=tok$valid; Path=/").setBody("sec$valid")
            }
            if (valid.isEmpty() || request.getHeader("Cookie") != "bc=tok$valid") return MockResponse().setResponseCode(401)
            return MockResponse().withWebSocketUpgrade(Talk())
        }

        private inner class Talk : WebSocketListener() {
            override fun onMessage(webSocket: WebSocket, text: String) {
                val (kind, value) = Json.parseToJsonElement(text).jsonObject.entries.single()
                if (kind == "hello") {
                    assertEquals("sec$valid", value.jsonObject.getValue("secret").jsonPrimitive.content)
                    open.add(webSocket)
                    webSocket.send("""{"welcome":{"proto":${Protocol.PROTO},"build":"test"}}""")
                    return
                }
                // A call without anything to say is only its name.
                val call = value.jsonObject.getValue("call")
                val name = (call as? JsonPrimitive)?.content ?: call.jsonObject.keys.single()
                val said = (call as? JsonObject)?.getValue(name)?.jsonObject ?: JsonObject(emptyMap())
                calls.add(name to said)
                if (silent) return
                if (name == "save_draft") draft = said.getValue("prompt").toString()
                val reply = if (name == "draft" || name == "save_draft") """{"draft":$draft}""" else "\"done\""
                webSocket.send("""{"reply":{"id":${value.jsonObject["id"]},"result":{"Ok":$reply}}}""")
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(1000, null)
            }
        }
    }

    private val desk = Computer()
    private val http = OkHttpClient()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val link = DaemonLink(http, scope, onConnected = {})
    private val writing = PerComputer { id ->
        WritingStore(File(tmp.root, "writing_$id.json"), callDaemon = { link.call(it, id) }, onChanged = {})
    }
    private val links = PerComputer { id -> LinkQueueStore(File(tmp.root, "link_queue_$id.json")) }
    private val laptop = HostConfig("laptop", "https://laptop.test:7447", "laptop", "bc", "t", "s", 1)
    private var known = listOf(laptop)

    @Before
    fun start() = desk.start()

    @After
    fun stop() {
        link.disconnect()
        scope.cancel()
        http.connectionPool.evictAll()
        http.dispatcher.executorService.shutdown()
        desk.server.shutdown()
    }

    /** As the vault and the controller do it. */
    private suspend fun pair(url: String = desk.url): HostConfig {
        val outcome = PairingClient(http).pair(desk.url, "desk", "2222-2222") as PairOutcome.Success
        val paired = known.pairedWith(outcome.host.copy(baseUrl = url))
        known = paired.hosts
        return paired.host
    }

    private suspend fun waitFor(what: (LinkState) -> Boolean) = withTimeout(5_000L) { link.state.first(what) }

    private suspend fun connect(host: HostConfig) {
        link.connect(host)
        waitFor { it is LinkState.Connected }
    }

    /** What the controller does once it is connected and the person opens the thread of the draft. */
    private suspend fun resume(host: HostConfig, draftOf: Long) {
        val store = writing.of(host.id)
        store.forgetLoaded()
        links.of(host.id).flush({ link.call(it, host.id) })
        for (item in store.allQueuedForResume()) store.deliver(item)
        store.loadDraft(draftOf)
    }

    @Test
    fun whatWaitedGoesOutOnceAfterTheComputerIsPairedAgain() = runBlocking {
        val first = pair()
        connect(first)
        desk.forgetThePhone()
        waitFor { it is LinkState.AuthLost }

        val store = writing.of(first.id)
        store.type(10, Prompt("the message"))
        store.deliver(store.enqueueSend(10, 3)!!)
        store.deliver((store.enqueueInlineReply(12, 3, "the reply") as InlineReply.Queued).message)
        store.type(11, Prompt("only on the phone"))
        store.saveDraft(11)
        links.of(first.id).enqueue(QueuedLink(url = "https://a.example", project = 4))
        assertTrue(desk.calls.isEmpty())

        val second = pair()
        assertEquals(first.id, second.id)
        assertEquals(listOf("tok2", "sec2"), listOf(second.token, second.secret))
        assertSame(store, writing.of(second.id))
        connect(second)
        resume(second, draftOf = 11)
        resume(second, draftOf = 11)

        assertEquals(
            listOf("the message", "the reply"),
            desk.sent("send").map { it.getValue("prompt").jsonObject.getValue("text").jsonPrimitive.content },
        )
        assertEquals(listOf("https://a.example"), desk.sent("save_link").map { it.getValue("url").jsonPrimitive.content })
        val drafts = desk.sent("save_draft")
        assertEquals(1, drafts.size)
        assertTrue("only on the phone" in drafts.single().toString())
        assertEquals("only on the phone", store.draft(11).mine.text)
        assertTrue(links.of(second.id).all().isEmpty())
    }

    @Test
    fun theVaultHasTheComputerOnceWithTheNewWayIn() = runBlocking {
        val first = pair()
        val second = pair(first.baseUrl.uppercase())
        assertEquals("only the letters differ", first.id, second.id)
        assertNotEquals(first.token, second.token)
        assertTrue(second.pairedAt >= first.pairedAt)
        assertEquals("the other one is left alone", listOf(laptop, second), known)

        // Removed by hand: a clean start.
        known = known.filterNot { it.id == second.id }
        assertNotEquals(first.id, pair().id)
    }

    @Test
    fun anAnswerToTheOldPairingIsNotTakenForOneToTheNew() = runBlocking {
        val first = pair()
        connect(first)
        desk.silent = true
        val asked = scope.async { link.call(DaemonCall.Links, first.id) }
        withTimeout(5_000L) { while (desk.calls.isEmpty()) delay(5) }

        // Still connected with the old one.
        val second = pair()
        link.connect(second)
        assertEquals(CallResult.Disconnected, withTimeout(5_000L) { asked.await() })
        waitFor { it is LinkState.Connected }
        desk.silent = false
        assertTrue(link.call(DaemonCall.Links, second.id) is CallResult.Ok)
        assertNotEquals(Push(first, ServerMsg.LinksInbox(1)), Push(second, ServerMsg.LinksInbox(1)))
    }

    @Test
    fun aNewPairingConnectsAgainEvenWithTheSameCredentials() = runBlocking {
        // The preview page gives everybody the same ones.
        val first = pair()
        connect(first)
        val before = desk.server.requestCount
        link.connect(first)
        assertEquals("the same pairing stays connected", before, desk.server.requestCount)
        connect(first.copy(pairedAt = first.pairedAt + 1))
        assertEquals(before + 1, desk.server.requestCount)
    }
}
