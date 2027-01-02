package com.takitanilabs.battlecruiser.nav

import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Reply
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

enum class Undo { Snooze, Unsnooze }

/** One line about what just happened. `undo` is what the button of it sends. With `links` it shows the refused ones. */
@Immutable
data class ThreadNotice(
    val id: Long,
    val text: String,
    val thread: Long? = null,
    val undo: Undo? = null,
    val links: Boolean = false,
)

/** The daemon says that something runs. Only a yes to its words ends that. */
@Immutable
data class CloseQuestion(val thread: Long, val title: String, val words: String)

@Immutable
data class ActionState(
    val busy: Set<Long> = emptySet(),
    /** One is asked at a time, and the others wait for it. */
    val questions: List<CloseQuestion> = emptyList(),
    val notice: ThreadNotice? = null,
) {
    val question: CloseQuestion? get() = questions.firstOrNull()
}

/**
 * Snoozes, wakes and closes threads. The row moves when the event of the daemon comes, so nothing is changed here.
 * `call` knows which computer the thread is of.
 */
class ThreadActions(
    private val scope: CoroutineScope,
    private val title: (Long) -> String,
    private val call: suspend (DaemonCall) -> CallResult<Reply>,
    private val put: (Long) -> Unit = {},
    private val noticeMs: () -> Long = { 6_000L },
) {
    private val _state = MutableStateFlow(ActionState())
    val state: StateFlow<ActionState> = _state.asStateFlow()

    /** Once for each thing that was done, for the finger that did it. It is not repeated to who listens later. */
    private val _done = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
    val done: SharedFlow<Unit> = _done.asSharedFlow()

    private var notices = 0L
    private var epoch = 0
    private var visit = 0
    private var fading: Job? = null

    fun snooze(thread: Long) = send(thread, DaemonCall.SnoozeThread(thread)) {
        put(thread)
        say("Snoozed. A new question or a message wakes it.", thread, Undo.Unsnooze)
    }

    fun unsnooze(thread: Long) = send(thread, DaemonCall.UnsnoozeThread(thread)) {
        say("Back in the open list.", thread, Undo.Snooze)
    }

    fun close(thread: Long) = close(thread, stop = false)

    private fun close(thread: Long, stop: Boolean) = send(thread, DaemonCall.CloseThread(thread, stop)) {
        put(thread)
        say("Closed. It is under Closed, and a message opens it again.", thread, null)
    }

    /** `question` is the one that was read. Another one may have come up since then. */
    fun closeAnyway(question: CloseQuestion) {
        if (question !in _state.value.questions) return
        keepOpen(question)
        close(question.thread, stop = true)
    }

    fun keepOpen(question: CloseQuestion) = _state.update { it.copy(questions = it.questions - question) }

    /** The person went somewhere else, so nothing is asked there about what they did before. */
    fun leave() {
        visit++
        _state.update { it.copy(questions = emptyList()) }
    }

    fun undo(notice: ThreadNotice) {
        val thread = notice.thread ?: return
        dismiss(notice)
        when (notice.undo) {
            Undo.Snooze -> snooze(thread)
            Undo.Unsnooze -> unsnooze(thread)
            null -> {}
        }
    }

    fun dismiss(notice: ThreadNotice) =
        _state.update { if (it.notice?.id == notice.id) it.copy(notice = null) else it }

    fun say(text: String, links: Boolean = false) = say(text, null, null, links)

    /** Another computer was chosen: its threads have the same numbers. */
    fun reset() {
        epoch++
        fading?.cancel()
        _state.value = ActionState()
    }

    /** The time belongs to the notice and not to the page that shows it, which may change in the meantime. */
    private fun say(text: String, thread: Long?, undo: Undo?, links: Boolean = false) {
        val notice = ThreadNotice(++notices, text, thread, undo, links)
        _state.update { it.copy(notice = notice) }
        if (thread != null) _done.tryEmit(Unit)
        fading?.cancel()
        fading = scope.launch {
            delay(noticeMs())
            dismiss(notice)
        }
    }

    private fun send(thread: Long, what: DaemonCall, done: () -> Unit) {
        if (thread in _state.value.busy) return
        val mine = epoch
        val from = visit
        _state.update { it.copy(busy = it.busy + thread) }
        scope.launch {
            val answer = call(what)
            if (mine != epoch) return@launch
            _state.update { it.copy(busy = it.busy - thread) }
            when (answer) {
                is CallResult.Ok -> done()
                CallResult.Disconnected -> say("The connection broke. Look whether it arrived, and try again.")
                is CallResult.Err -> when {
                    answer.error.code == "denied" ->
                        say("Battlecruiser on the computer has to be updated before a phone can do this.")
                    answer.error.code == "busy" && what is DaemonCall.CloseThread && !what.stop -> if (from == visit) {
                        val question = CloseQuestion(thread, title(thread), answer.error.message)
                        _state.update { it.copy(questions = it.questions + question) }
                    } else {
                        say("\"${title(thread).ifBlank { "Untitled" }}\" is still open. ${answer.error.message}")
                    }
                    else -> say(answer.error.message)
                }
            }
        }
    }
}
