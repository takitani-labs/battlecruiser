package com.takitanilabs.battlecruiser.net

import com.takitanilabs.battlecruiser.BuildConfig
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.proto.Reply
import com.takitanilabs.battlecruiser.proto.ServerMsg
import com.takitanilabs.battlecruiser.proto.WireCodec
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.min

sealed interface LinkState {
    data object Disconnected : LinkState
    data object Connecting : LinkState
    data class Connected(val daemonBuild: String, val daemonProto: Int = Protocol.PROTO) : LinkState
    data class Reconnecting(val attempt: Int, val reason: String?) : LinkState
    data object AuthLost : LinkState
    data class ProtocolMismatch(val daemonProto: Int, val daemonBuild: String) : LinkState
}

/** What a computer said on its own, and by which pairing. A new pairing of the same computer starts over. */
data class Push(val host: HostConfig, val msg: ServerMsg)

/**
 * Persistent, auto-reconnecting WebSocket transport speaking `bc-proto` v38+ to `battlecruiserd`.
 * Guarantees in-order push delivery and cancels all pending calls immediately on drop.
 */
class DaemonLink(
    private val http: OkHttpClient,
    private val scope: CoroutineScope,
    private val onConnected: (hostId: String) -> Unit,
) {
    companion object {
        private const val INITIAL_BACKOFF_MS = 400L
        private const val MAX_BACKOFF_MS = 8_000L
        private const val CONNECT_TIMEOUT_MS = 8_000L
        private const val HEALTH_TIMEOUT_MS = 3_000L
    }

    private val _state = MutableStateFlow<LinkState>(LinkState.Disconnected)
    val state: StateFlow<LinkState> = _state.asStateFlow()

    private val pushChannel = Channel<Push>(capacity = 2048, onBufferOverflow = BufferOverflow.SUSPEND)
    val pushes: Flow<Push> = pushChannel.receiveAsFlow()

    private val callIdSeq = AtomicLong(1L)
    private val inFlight = ConcurrentHashMap<Long, CompletableDeferred<CallResult<Reply>>>()
    private val lock = Any()

    @Volatile private var host: HostConfig? = null
    @Volatile private var socket: WebSocket? = null
    @Volatile private var generation: Long = 0L
    @Volatile private var heardAtMs: Long = 0L
    @Volatile private var active: Boolean = false
    private var attemptCount: Int = 0
    private var negotiatedProto: Int? = null
    private val triedProtos = mutableSetOf<Int>()
    private var reconnectJob: Job? = null
    private var handshakeTimeoutJob: Job? = null

    fun connect(target: HostConfig) {
        synchronized(lock) {
            if (host == target && active && (socket != null || reconnectJob?.isActive == true)) {
                return
            }
            host = target
            active = true
            attemptCount = 0
            negotiatedProto = null
            triedProtos.clear()
            openLocked()
        }
    }

    fun disconnect() {
        val pendingToFail: List<CompletableDeferred<CallResult<Reply>>>
        synchronized(lock) {
            active = false
            generation++
            negotiatedProto = null
            triedProtos.clear()
            reconnectJob?.cancel()
            reconnectJob = null
            handshakeTimeoutJob?.cancel()
            handshakeTimeoutJob = null
            socket?.close(1000, "client disconnect")
            socket = null
            pendingToFail = drainPending()
            _state.value = LinkState.Disconnected
        }
        pendingToFail.forEach { it.complete(CallResult.Disconnected) }
    }

    fun reconnectNow() {
        synchronized(lock) {
            if (!active || host == null) return
            if (_state.value is LinkState.AuthLost) return
            if (_state.value is LinkState.ProtocolMismatch) {
                negotiatedProto = null
            }
            triedProtos.clear()
            attemptCount = 0
            reconnectJob?.cancel()
            reconnectJob = null
            openLocked()
        }
    }

    /**
     * Probes an idle socket after wake/resume. If the daemon does not answer within 3s, forces a clean reconnect.
     */
    fun checkHealth(staleAfterMs: Long = 0L) {
        val current = host ?: return
        if (!active) return
        val st = _state.value
        if (st is LinkState.AuthLost || st is LinkState.ProtocolMismatch) return
        if (socket == null) {
            reconnectNow()
            return
        }
        val now = System.currentTimeMillis()
        if (heardAtMs > 0L && now - heardAtMs < staleAfterMs) return
        heardAtMs = now
        val waitMs = if (staleAfterMs > 0L && inFlight.isNotEmpty()) 20_000L else HEALTH_TIMEOUT_MS
        scope.launch(Dispatchers.IO) {
            val res = withTimeoutOrNull(waitMs) {
                call(DaemonCall.Close(0L))
            }
            if (res == null && host == current && active) {
                synchronized(lock) {
                    if (active && host == current) {
                        openLocked()
                    }
                }
            }
        }
    }

    /** With a `hostId` only to that computer, and never to the one that is connected by now instead. */
    suspend fun call(call: DaemonCall, hostId: String? = null): CallResult<Reply> {
        val ws = synchronized(lock) {
            // Before the welcome a call would arrive ahead of the greeting, and the daemon hangs up.
            socket.takeIf { _state.value is LinkState.Connected && (hostId == null || host?.id == hostId) }
        } ?: return CallResult.Disconnected
        val id = callIdSeq.getAndIncrement()
        val deferred = CompletableDeferred<CallResult<Reply>>()
        inFlight[id] = deferred
        val payload = WireCodec.encodeCall(id, call)
        val sent = try {
            ws.send(payload)
        } catch (_: Throwable) {
            false
        }
        if (!sent) {
            inFlight.remove(id)
            return CallResult.Disconnected
        }
        return try {
            deferred.await()
        } finally {
            inFlight.remove(id)
        }
    }

    private fun openLocked() {
        val target = host ?: return
        generation++
        val myGen = generation
        val protoToSend = negotiatedProto ?: Protocol.PROTO
        triedProtos.add(protoToSend)
        reconnectJob?.cancel()
        reconnectJob = null
        handshakeTimeoutJob?.cancel()
        socket?.cancel()
        socket = null
        heardAtMs = 0L
        drainPending().forEach { it.complete(CallResult.Disconnected) }

        _state.value = if (attemptCount == 0) {
            LinkState.Connecting
        } else {
            LinkState.Reconnecting(attemptCount, null)
        }

        val request = Request.Builder()
            .url(target.wsUrl)
            .header("Origin", target.origin)
            .header("Cookie", target.cookieHeader)
            .header("User-Agent", PairingClient.userAgent())
            .build()

        val ws = http.newWebSocket(request, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                synchronized(lock) {
                    if (myGen != generation || !active) {
                        webSocket.cancel()
                        return
                    }
                }
                val hello = WireCodec.encodeHello(
                    proto = protoToSend,
                    build = "android-${BuildConfig.VERSION_NAME}",
                    secret = target.secret,
                )
                webSocket.send(hello)
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                if (myGen != generation) return
                heardAtMs = System.currentTimeMillis()
                val msg = WireCodec.decodeServerMsg(text) ?: return
                when (msg) {
                    is ServerMsg.Welcome -> {
                        synchronized(lock) {
                            if (myGen != generation) return
                            handshakeTimeoutJob?.cancel()
                            handshakeTimeoutJob = null
                            attemptCount = 0
                            val activeProto = msg.proto.takeIf { it > 0 } ?: protoToSend
                            negotiatedProto = activeProto
                            triedProtos.clear()
                            _state.value = LinkState.Connected(msg.build, activeProto)
                        }
                        onConnected(target.id)
                    }
                    is ServerMsg.Refused -> {
                        var retry = false
                        var pendingToFail: List<CompletableDeferred<CallResult<Reply>>> = emptyList()
                        synchronized(lock) {
                            if (myGen != generation) return
                            handshakeTimeoutJob?.cancel()
                            handshakeTimeoutJob = null
                            reconnectJob?.cancel()
                            reconnectJob = null
                            socket = null
                            if (active && msg.proto >= Protocol.MIN_PROTO && msg.proto !in triedProtos) {
                                negotiatedProto = msg.proto
                                retry = true
                                openLocked()
                            } else {
                                _state.value = LinkState.ProtocolMismatch(msg.proto, msg.build)
                                pendingToFail = drainPending()
                            }
                        }
                        webSocket.close(1000, if (retry) "negotiate protocol" else "protocol mismatch")
                        pendingToFail.forEach { it.complete(CallResult.Disconnected) }
                    }
                    is ServerMsg.ReplyMsg -> {
                        inFlight.remove(msg.id)?.complete(msg.result)
                    }
                    else -> {
                        pushChannel.trySend(Push(target, msg))
                    }
                }
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(1000, null)
                handleDrop(myGen, code, reason.ifBlank { null }, httpStatus = null)
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                handleDrop(myGen, code, reason.ifBlank { null }, httpStatus = null)
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                handleDrop(myGen, code = null, reason = t.localizedMessage, httpStatus = response?.code)
            }
        })
        socket = ws

        handshakeTimeoutJob = scope.launch(Dispatchers.IO) {
            delay(CONNECT_TIMEOUT_MS)
            val timedOut = synchronized(lock) {
                myGen == generation && active && _state.value !is LinkState.Connected
            }
            if (timedOut) {
                ws.cancel()
                handleDrop(myGen, code = null, reason = "Connection timed out", httpStatus = null)
            }
        }
    }

    private fun handleDrop(myGen: Long, code: Int?, reason: String?, httpStatus: Int?) {
        val pending: List<CompletableDeferred<CallResult<Reply>>>
        val shouldRetry: Boolean
        val backoffMs: Long
        synchronized(lock) {
            if (myGen != generation) return
            handshakeTimeoutJob?.cancel()
            handshakeTimeoutJob = null
            socket = null
            pending = drainPending()

            if (!active) {
                _state.value = LinkState.Disconnected
                shouldRetry = false
                backoffMs = 0L
            } else if (_state.value is LinkState.ProtocolMismatch) {
                shouldRetry = false
                backoffMs = 0L
            } else if (code == Protocol.WRONG_SECRET_CODE || httpStatus == 401) {
                _state.value = LinkState.AuthLost
                shouldRetry = false
                backoffMs = 0L
            } else {
                attemptCount++
                triedProtos.clear()
                val shift = min(attemptCount - 1, 5)
                backoffMs = min(INITIAL_BACKOFF_MS shl shift, MAX_BACKOFF_MS)
                _state.value = LinkState.Reconnecting(attemptCount, reason)
                shouldRetry = true
            }
        }
        pending.forEach { it.complete(CallResult.Disconnected) }

        if (shouldRetry) {
            synchronized(lock) {
                if (myGen != generation || !active) return
                reconnectJob?.cancel()
                reconnectJob = scope.launch(Dispatchers.IO) {
                    delay(backoffMs)
                    synchronized(lock) {
                        if (myGen == generation && active) {
                            openLocked()
                        }
                    }
                }
            }
        }
    }

    private fun drainPending(): List<CompletableDeferred<CallResult<Reply>>> {
        val copy = inFlight.values.toList()
        inFlight.clear()
        return copy
    }
}
