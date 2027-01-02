package com.takitanilabs.battlecruiser.proto

import androidx.compose.runtime.Immutable

object Protocol {
    const val PROTO: Int = 55
    const val MIN_PROTO: Int = 38
    const val WRONG_SECRET_CODE: Int = 4001
    const val SAMPLE_RATE: Int = 16_000
    const val MAX_RECORDING_MS: Long = 180_000L
    const val MAX_WRITE_DOWN_SAMPLES: Int = 3_000_000
    const val MAX_PROMPT_BYTES: Int = 1024 * 1024
    const val DEFAULT_PORT: Int = 7447
}

@Immutable
data class Account(
    val id: Long,
    val engine: String,
    val agent: String = "",
    val name: String = "",
    val present: Boolean = true,
    val used: Boolean? = true,
    val limitedUntil: Long? = null,
)

@Immutable
data class Config(
    val account: Long,
    val model: String? = null,
    val effort: String? = null,
    val ultracode: Boolean = false,
    val mode: String? = null,
)

@Immutable
data class Project(
    val id: Long,
    val path: String,
    val name: String,
    val config: Config? = null,
    val inWorktree: Boolean? = null,
)

@Immutable
data class Worktree(
    val branch: String? = null,
    val base: String? = null,
    val folder: String = "",
    val removed: Boolean = false,
)

@Immutable
data class Tree(
    val folder: String,
    val branch: String? = null,
    val gone: Boolean = false,
)

@Immutable
data class Highlight(
    val at: Long,
    val text: String,
)

@Immutable
data class Suggestion(
    val turn: Long,
    val text: String,
)

@Immutable
data class QuickReply(
    val norm: String,
    val text: String,
    val pinned: Boolean,
)

@Immutable
sealed interface ThreadState {
    data object Approval : ThreadState
    data object Question : ThreadState
    data object Working : ThreadState
    data object Background : ThreadState
    data class Limited(val until: Long?) : ThreadState
    data object Failed : ThreadState
    data object Idle : ThreadState
    data class Unknown(val name: String) : ThreadState

    val needsYou: Boolean
        get() = this is Approval || this is Question
}

@Immutable
data class ThreadInfo(
    val id: Long,
    val project: Long,
    val title: String,
    val config: Config,
    val state: ThreadState,
    val since: Long,
    val returned: Long,
    val unseen: Boolean,
    val worktree: Worktree? = null,
    val elsewhere: Tree? = null,
    val closed: Long? = null,
    val snoozed: Long? = null,
    val highlights: List<Highlight> = emptyList(),
    val highlightsMore: Int = 0,
    val suggestion: Suggestion? = null,
    val openedBy: Long? = null,
) {
    val needsYou: Boolean get() = state.needsYou
    val isOpen: Boolean get() = closed == null && snoozed == null
    val branch: String? get() = (elsewhere?.branch ?: worktree?.branch)?.takeIf { it.isNotBlank() }
}

@Immutable
data class Turn(
    val id: Long,
    val account: Long?,
    val byAgent: Boolean,
    val at: Long,
    val end: TurnEnd? = null,
)

@Immutable
data class TurnEnd(
    val at: Long,
    val outcome: Outcome,
)

@Immutable
sealed interface Outcome {
    data object Completed : Outcome
    data object Stopped : Outcome
    data class Failed(val failure: Failure) : Outcome
    data class Unknown(val name: String) : Outcome
}

@Immutable
sealed interface Failure {
    data class NoProgram(val path: String) : Failure
    data class NoFolder(val path: String) : Failure
    data class SignedOut(val command: String) : Failure
    data class Limit(val name: String, val until: Long?) : Failure
    data object NoSession : Failure
    data object SessionLost : Failure
    data class Exited(val code: Int?, val signal: Int?, val error: String) : Failure
    data object DaemonStopped : Failure
    data class Agent(val message: String) : Failure
    data class Unknown(val name: String) : Failure
}

@Immutable
data class Picture(
    val id: String,
    val width: Int,
    val height: Int,
    val bytes: Long,
)

@Immutable
data class Prompt(
    val text: String = "",
    val pictures: List<Picture> = emptyList(),
) {
    val isEmpty: Boolean get() = text.isEmpty() && pictures.isEmpty()
    val isBlank: Boolean get() = text.isBlank() && pictures.isEmpty()
}

@Immutable
data class Draft(
    val prompt: Prompt = Prompt(),
    val worktree: Boolean? = null,
)

@Immutable
data class Original(
    val width: Int,
    val height: Int,
    val bytes: Long,
)

@Immutable
data class Look(
    val picture: Picture? = null,
    val error: String? = null,
    val file: String? = null,
    val original: Original? = null,
)

@Immutable
sealed interface PartFormat {
    data object Command : PartFormat
    data object Output : PartFormat
    data class Source(val from: Int) : PartFormat
    data object Diff : PartFormat
    data object Markdown : PartFormat
    data object Plain : PartFormat
}

@Immutable
data class Part(
    val format: PartFormat,
    val before: Long = 0L,
    val bytes: Long = 0L,
    val total: Long = 0L,
    val file: String? = null,
    val picture: Look? = null,
)

@Immutable
data class Changed(
    val added: Int = 0,
    val removed: Int = 0,
)

@Immutable
data class Outside(
    val engine: String,
    val account: Long? = null,
    val thread: Long? = null,
)

@Immutable
data class Tool(
    val name: String,
    val kind: String,
    val label: String,
    val detail: String,
    val note: String,
    val changed: Changed? = null,
    val outside: Outside? = null,
)

@Immutable
sealed interface Notice {
    data class Compacted(val before: Long?, val after: Long?) : Notice
    data class Switched(val from: Long, val to: Long) : Notice
    data class Said(val warning: Boolean, val text: String) : Notice
    data class Unknown(val name: String) : Notice
}

@Immutable
sealed interface Content {
    data class User(val prompt: Prompt) : Content
    data class Text(val text: String) : Content
    data class Thinking(val text: String) : Content
    data class ToolCall(val tool: Tool) : Content
    data class NoticeItem(val notice: Notice) : Content
    data class Unknown(val name: String) : Content
}

@Immutable
data class Item(
    val id: Long,
    val turn: Long?,
    val at: Long,
    val ended: Long?,
    val status: String,
    val content: Content,
    val parts: List<Part> = emptyList(),
)

@Immutable
sealed interface Activity {
    data object Resting : Activity
    data object Starting : Activity
    data object Working : Activity
    data object Compacting : Activity
    data class Retrying(val attempt: Int, val of: Int, val at: Long, val why: String) : Activity
    data class Stopping(val since: Long) : Activity
    data class Unknown(val name: String) : Activity
}

@Immutable
data class Pending(
    val request: String,
    val prompt: Prompt,
    val state: String,
)

@Immutable
data class Choice(
    val label: String,
    val text: String,
    val preview: String? = null,
)

@Immutable
data class Question(
    val header: String,
    val text: String,
    val multi: Boolean,
    val choicesOnly: Boolean = false,
    val choices: List<Choice> = emptyList(),
)

@Immutable
sealed interface Ask {
    data class Questions(val questions: List<Question>) : Ask
    data class Approval(val title: String, val subject: String, val reason: String) : Ask
    data class Unknown(val name: String) : Ask
}

@Immutable
data class OpenAsk(
    val id: Long,
    val ask: Ask,
)

@Immutable
sealed interface Answer {
    data class Choices(val choices: List<List<String>>) : Answer
    data object Allow : Answer
    data object Deny : Answer
}

@Immutable
data class Live(
    val activity: Activity = Activity.Resting,
    val pending: List<Pending> = emptyList(),
    val asks: List<OpenAsk> = emptyList(),
    val background: List<String> = emptyList(),
    val sessions: List<Long> = emptyList(),
)

@Immutable
data class Page(
    val turns: List<Turn> = emptyList(),
    val items: List<Item> = emptyList(),
    val more: Long? = null,
)

@Immutable
data class Transcript(
    val page: Page = Page(),
    val live: Live = Live(),
)

@Immutable
data class Change(
    val thread: Long,
    val turns: List<Turn> = emptyList(),
    val items: List<Item> = emptyList(),
    val removed: List<Long> = emptyList(),
    val live: Live? = null,
)

@Immutable
data class Append(
    val thread: Long,
    val item: Long,
    val at: Long,
    val text: String,
)

@Immutable
data class SavedLink(
    val id: Long,
    val url: String,
    val canonical: String = "",
    val source: String = "manual",
    val title: String = "",
    val author: String = "",
    val body: String = "",
    val expandedUrls: List<String> = emptyList(),
    val note: String = "",
    val project: Long? = null,
    val summary: String = "",
    val noise: Boolean = false,
    val noiseReason: String = "",
    val contentSaved: Boolean = false,
    val triaged: Boolean = false,
    val archived: Boolean = false,
    val enriched: Boolean = false,
    val createdAt: Long = 0L,
    val updatedAt: Long = 0L,
    val usedIn: List<Long> = emptyList(),
)

@Immutable
data class Shell(
    val off: Set<String> = emptySet(),
    val accounts: List<Account> = emptyList(),
    val projects: List<Project> = emptyList(),
    val threads: List<ThreadInfo> = emptyList(),
    val linksInbox: Long = 0L,
) {
    // Built where the shell is, which is never the UI thread.
    val accountsById: Map<Long, Account> = accounts.associateBy { it.id }
    val projectsById: Map<Long, Project> = projects.associateBy { it.id }
    val threadsById: Map<Long, ThreadInfo> = threads.associateBy { it.id }
}

@Immutable
data class Heard(
    val text: String,
    val translationError: String? = null,
)

@Immutable
data class CallError(
    val code: String,
    val message: String,
)

sealed interface CallResult<out T> {
    data class Ok<T>(val value: T) : CallResult<T>
    data class Err(val error: CallError) : CallResult<Nothing>
    data object Disconnected : CallResult<Nothing>
}

sealed interface Reply {
    data object Done : Reply
    data class ShellReply(val shell: Shell) : Reply
    data class Opened(val transcript: Transcript) : Reply
    data class Older(val page: Page) : Reply
    data class Body(val text: String) : Reply
    data class DraftReply(val draft: Draft) : Reply
    data class QuickReplies(val list: List<QuickReply>) : Reply
    data class Data(val base64: String) : Reply
    data class HeardReply(val heard: Heard) : Reply
    data class LinksReply(val list: List<SavedLink>) : Reply
    data class LinkReply(val link: SavedLink) : Reply
    data class Unknown(val name: String) : Reply
}

sealed interface ServerMsg {
    data class Welcome(val proto: Int, val build: String) : ServerMsg
    data class Refused(val proto: Int, val build: String, val running: Int) : ServerMsg
    data object Stopping : ServerMsg
    data class ReplyMsg(val id: Long, val result: CallResult<Reply>) : ServerMsg
    data class AccountMsg(val account: Account) : ServerMsg
    data class ProjectMsg(val project: Project) : ServerMsg
    data class ProjectGone(val projectId: Long) : ServerMsg
    data class ThreadMsg(val thread: ThreadInfo) : ServerMsg
    data class DraftMsg(val threadId: Long?, val draft: Draft) : ServerMsg
    data class OffMsg(val features: Set<String>) : ServerMsg
    data object QuickRepliesChanged : ServerMsg
    data class ChangeMsg(val change: Change) : ServerMsg
    data class AppendMsg(val append: Append) : ServerMsg
    data class LinkMsg(val link: SavedLink) : ServerMsg
    data class LinkGone(val id: Long) : ServerMsg
    data class LinksInbox(val count: Long) : ServerMsg
    data class Ignored(val kind: String) : ServerMsg
}

sealed interface DaemonCall {
    data object Watch : DaemonCall
    data class Open(val thread: Long) : DaemonCall
    data class Close(val thread: Long) : DaemonCall
    data class Older(val thread: Long, val before: Long) : DaemonCall
    data class Body(val item: Long, val part: Int) : DaemonCall
    data class PictureData(val id: String, val small: Boolean) : DaemonCall
    data class QuickReplies(val project: Long?) : DaemonCall
    data class Send(
        val request: String,
        val thread: Long,
        val account: Long,
        val was: Prompt,
        val prompt: Prompt,
    ) : DaemonCall
    data class TakeBack(val thread: Long, val request: String) : DaemonCall
    data class Stop(val thread: Long, val force: Boolean = false) : DaemonCall
    data class AnswerAsk(val thread: Long, val ask: Long, val answer: Answer) : DaemonCall
    data class Seen(val thread: Long, val turn: Long) : DaemonCall
    data class SnoozeThread(val thread: Long) : DaemonCall
    data class UnsnoozeThread(val thread: Long) : DaemonCall
    data class CloseThread(val thread: Long, val stop: Boolean) : DaemonCall
    data class GetDraft(val thread: Long) : DaemonCall
    data class SaveDraft(val thread: Long, val was: Prompt, val prompt: Draft) : DaemonCall
    data class WriteDown(val samplesBase64: String) : DaemonCall
    data object Links : DaemonCall
    data class SaveLink(
        val url: String,
        val title: String? = null,
        val note: String? = null,
        val source: String = "phone",
        val project: Long? = null,
    ) : DaemonCall
    data class UpdateLink(
        val id: Long,
        val note: String? = null,
        val archived: Boolean? = null,
        val project: Long? = null,
        val clearProject: Boolean = false,
        val noise: Boolean? = null,
    ) : DaemonCall
    data class DeleteLink(val id: Long) : DaemonCall
}
