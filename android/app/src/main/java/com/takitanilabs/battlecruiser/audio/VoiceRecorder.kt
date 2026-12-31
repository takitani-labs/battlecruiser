package com.takitanilabs.battlecruiser.audio

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.util.Base64
import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.proto.Reply
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.sqrt

enum class VoicePhase {
    Idle,
    Listening,
    Writing,
    Failed,
}

@Immutable
data class VoiceState(
    val threadId: Long? = null,
    val phase: VoicePhase = VoicePhase.Idle,
    val startedAt: Long = 0L,
    val level: Float = 0f,
    val mutedWarning: Boolean = false,
    val error: String = "",
    val hasRetryAudio: Boolean = false,
    val lostConnection: Boolean = false,
) {
    val active: Boolean get() = phase == VoicePhase.Listening || phase == VoicePhase.Writing
}

/**
 * Direct 16 kHz 16-bit mono little-endian PCM recorder using Android's `AudioRecord`.
 * Zero transcoding or resampling latency: bytes go straight into `Call::WriteDown`.
 */
class VoiceRecorder(
    private val scope: CoroutineScope,
    private val callDaemon: suspend (DaemonCall) -> CallResult<Reply>,
    private val onTranscribed: (threadId: Long, text: String, translationError: String?) -> Unit,
) {
    companion object {
        private const val SILENCE_THRESHOLD = 0.015f
        private const val SILENCE_WARNING_MS = 2_000L
        private const val LOST_MSG = "The connection was lost. What you said is still here."
    }

    private val _state = MutableStateFlow(VoiceState())
    val state: StateFlow<VoiceState> = _state.asStateFlow()

    @Volatile private var recordJob: Job? = null
    @Volatile private var stopRequested: Boolean = false
    private var keptPcm: ByteArray? = null
    private var keptThreadId: Long? = null

    fun isActiveFor(threadId: Long): Boolean {
        val s = _state.value
        return s.threadId == threadId && s.active
    }

    fun onDictationDisabled() {
        cancel()
    }

    fun leaveThread(threadId: Long) {
        val s = _state.value
        if (s.threadId == threadId && s.phase == VoicePhase.Listening) {
            stopAndTranscribe()
        }
    }

    fun onReconnected() {
        val s = _state.value
        if (s.phase == VoicePhase.Failed && s.lostConnection && keptPcm != null) {
            retry()
        }
    }

    @SuppressLint("MissingPermission")
    fun start(threadId: Long) {
        val cur = _state.value
        if (cur.phase == VoicePhase.Listening && cur.threadId == threadId) {
            stopAndTranscribe()
            return
        }
        cancel()

        stopRequested = false
        keptPcm = null
        keptThreadId = threadId
        val startedAt = System.currentTimeMillis()
        _state.value = VoiceState(
            threadId = threadId,
            phase = VoicePhase.Listening,
            startedAt = startedAt,
        )

        recordJob = scope.launch(Dispatchers.IO) {
            val minBuf = AudioRecord.getMinBufferSize(
                Protocol.SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
            )
            if (minBuf <= 0) {
                _state.value = VoiceState(
                    threadId = threadId,
                    phase = VoicePhase.Failed,
                    error = "No compatible microphone format is available on this device.",
                )
                return@launch
            }
            val bufferBytes = maxOf(minBuf * 2, 3200) // >= 100ms chunks
            val recorder = createRecorder(bufferBytes)
            if (recorder == null) {
                _state.value = VoiceState(
                    threadId = threadId,
                    phase = VoicePhase.Failed,
                    error = "Could not open the microphone. Check microphone permission in Android settings.",
                )
                return@launch
            }

            val pcmOut = ByteArrayOutputStream(Protocol.SAMPLE_RATE * 2 * 10)
            val shortBuf = ShortArray(640) // 40ms frames for crisp 25Hz meter
            val byteBuf = ByteArray(shortBuf.size * 2)
            val maxBytes = (Protocol.SAMPLE_RATE * 2L * (Protocol.MAX_RECORDING_MS / 1000L)).toInt()
            var lastSoundAt = System.currentTimeMillis()

            try {
                recorder.startRecording()
                while (isActive && !stopRequested && pcmOut.size() < maxBytes) {
                    val read = recorder.read(shortBuf, 0, shortBuf.size)
                    if (read <= 0) continue

                    // Pack little-endian 16-bit PCM directly (no resampling needed).
                    val bb = ByteBuffer.wrap(byteBuf).order(ByteOrder.LITTLE_ENDIAN)
                    var sumSq = 0.0
                    for (i in 0 until read) {
                        val sample = shortBuf[i]
                        bb.putShort(sample)
                        val norm = sample / 32768.0
                        sumSq += norm * norm
                    }
                    pcmOut.write(byteBuf, 0, read * 2)

                    val rms = sqrt(sumSq / read).toFloat()
                    val meter = (rms * 4.2f).coerceIn(0f, 1f)
                    val now = System.currentTimeMillis()
                    if (rms >= SILENCE_THRESHOLD) {
                        lastSoundAt = now
                    }
                    val muted = now - lastSoundAt >= SILENCE_WARNING_MS && now - startedAt >= SILENCE_WARNING_MS
                    _state.value = _state.value.copy(level = meter, mutedWarning = muted)
                }
            } catch (e: Throwable) {
                _state.value = VoiceState(
                    threadId = threadId,
                    phase = VoicePhase.Failed,
                    error = "Recording failed: ${e.localizedMessage ?: "audio error"}",
                )
                return@launch
            } finally {
                runCatching { recorder.stop() }
                runCatching { recorder.release() }
            }

            if (!isActive) return@launch
            val pcm = pcmOut.toByteArray()
            if (pcm.isEmpty()) {
                _state.value = VoiceState()
                return@launch
            }
            keptPcm = pcm
            keptThreadId = threadId
            uploadPcm(threadId, pcm)
        }
    }

    fun stopAndTranscribe() {
        stopRequested = true
    }

    fun retry() {
        val pcm = keptPcm ?: return
        val threadId = keptThreadId ?: return
        recordJob?.cancel()
        recordJob = scope.launch(Dispatchers.IO) {
            uploadPcm(threadId, pcm)
        }
    }

    fun cancel() {
        stopRequested = true
        recordJob?.cancel()
        recordJob = null
        keptPcm = null
        keptThreadId = null
        _state.value = VoiceState()
    }

    private suspend fun uploadPcm(threadId: Long, pcm: ByteArray) {
        _state.value = VoiceState(
            threadId = threadId,
            phase = VoicePhase.Writing,
            hasRetryAudio = true,
        )
        val chunkBytes = Protocol.MAX_WRITE_DOWN_SAMPLES * 2
        val texts = ArrayList<String>()
        var translationFault: String? = null
        var offset = 0
        while (offset == 0 || offset < pcm.size) {
            val end = minOf(offset + chunkBytes, pcm.size)
            val slice = if (offset == 0 && end == pcm.size) pcm else pcm.copyOfRange(offset, end)
            val b64 = Base64.encodeToString(slice, Base64.NO_WRAP)
            when (val res = callDaemon(DaemonCall.WriteDown(b64))) {
                CallResult.Disconnected -> {
                    _state.value = VoiceState(
                        threadId = threadId,
                        phase = VoicePhase.Failed,
                        error = LOST_MSG,
                        hasRetryAudio = true,
                        lostConnection = true,
                    )
                    return
                }
                is CallResult.Err -> {
                    _state.value = VoiceState(
                        threadId = threadId,
                        phase = VoicePhase.Failed,
                        error = res.error.message,
                        hasRetryAudio = true,
                        lostConnection = false,
                    )
                    return
                }
                is CallResult.Ok -> {
                    val heard = (res.value as? Reply.HeardReply)?.heard
                    if (heard != null) {
                        if (heard.text.isNotBlank()) texts.add(heard.text)
                        if (translationFault == null && !heard.translationError.isNullOrBlank()) {
                            translationFault = heard.translationError
                        }
                    }
                }
            }
            offset = end
        }

        // Discard audio immediately after transcription, per Battlecruiser privacy rule.
        keptPcm = null
        keptThreadId = null
        _state.value = VoiceState()
        val combined = texts.joinToString(" ").trim()
        if (combined.isNotEmpty()) {
            onTranscribed(threadId, combined, translationFault)
        }
    }

    @SuppressLint("MissingPermission")
    private fun createRecorder(bufferBytes: Int): AudioRecord? {
        for (source in intArrayOf(MediaRecorder.AudioSource.VOICE_RECOGNITION, MediaRecorder.AudioSource.MIC)) {
            val candidate = runCatching {
                AudioRecord(
                    source,
                    Protocol.SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    bufferBytes,
                )
            }.getOrNull()
            if (candidate != null && candidate.state == AudioRecord.STATE_INITIALIZED) {
                return candidate
            }
            candidate?.release()
        }
        return null
    }
}
