package com.takitanilabs.battlecruiser.proto

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

/**
 * Exact 1:1 encoder/decoder for `bc-proto` v38+ JSON (Rust serde default externally-tagged enums).
 */
object WireCodec {
    val json = Json {
        ignoreUnknownKeys = true
        isLenient = false
        encodeDefaults = true
    }

    fun encodeHello(proto: Int, build: String, secret: String?): String = buildJsonObject {
        put(
            "hello",
            buildJsonObject {
                put("proto", proto)
                put("build", build)
                if (secret != null) put("secret", secret) else put("secret", JsonNull)
            },
        )
    }.toString()

    fun encodeCall(id: Long, call: DaemonCall): String = buildJsonObject {
        put(
            "call",
            buildJsonObject {
                put("id", id)
                put("call", encodeCallBody(call))
            },
        )
    }.toString()

    fun encodeCallBody(call: DaemonCall): JsonElement = when (call) {
        DaemonCall.Watch -> JsonPrimitive("watch")
        is DaemonCall.Open -> tagged("open") { put("thread", call.thread) }
        is DaemonCall.Close -> tagged("close") { put("thread", call.thread) }
        is DaemonCall.Older -> tagged("older") {
            put("thread", call.thread)
            put("before", call.before)
        }
        is DaemonCall.Body -> tagged("body") {
            put("item", call.item)
            put("part", call.part)
        }
        is DaemonCall.PictureData -> tagged("picture") {
            put("id", call.id)
            put("small", call.small)
        }
        is DaemonCall.QuickReplies -> tagged("quick_replies") {
            if (call.project != null) put("project", call.project) else put("project", JsonNull)
        }
        is DaemonCall.Send -> tagged("send") {
            put("request", call.request)
            put("thread", call.thread)
            put("account", call.account)
            put("was", encodePrompt(call.was))
            put("prompt", encodePrompt(call.prompt))
        }
        is DaemonCall.TakeBack -> tagged("take_back") {
            put("thread", call.thread)
            put("request", call.request)
        }
        is DaemonCall.Stop -> tagged("stop") {
            put("thread", call.thread)
            put("force", call.force)
        }
        is DaemonCall.AnswerAsk -> tagged("answer") {
            put("thread", call.thread)
            put("ask", call.ask)
            put("answer", encodeAnswer(call.answer))
        }
        is DaemonCall.Seen -> tagged("seen") {
            put("thread", call.thread)
            put("turn", call.turn)
        }
        is DaemonCall.SnoozeThread -> tagged("snooze_thread") { put("thread", call.thread) }
        is DaemonCall.UnsnoozeThread -> tagged("unsnooze_thread") { put("thread", call.thread) }
        is DaemonCall.CloseThread -> tagged("close_thread") {
            put("thread", call.thread)
            put("stop", call.stop)
        }
        is DaemonCall.GetDraft -> tagged("draft") {
            put("place", encodeThreadPlace(call.thread))
        }
        is DaemonCall.SaveDraft -> tagged("save_draft") {
            put("place", encodeThreadPlace(call.thread))
            put("was", encodePrompt(call.was))
            put("prompt", encodeDraft(call.prompt))
        }
        is DaemonCall.WriteDown -> tagged("write_down") {
            put("samples", call.samplesBase64)
        }
        DaemonCall.Links -> JsonPrimitive("links")
        is DaemonCall.SaveLink -> tagged("save_link") {
            put("url", call.url)
            call.title?.takeIf { it.isNotBlank() }?.let { put("title", it) }
            call.note?.takeIf { it.isNotBlank() }?.let { put("note", it) }
            put("source", call.source)
            call.project?.let { put("project", it) }
        }
        is DaemonCall.UpdateLink -> tagged("update_link") {
            put("id", call.id)
            call.note?.let { put("note", it) }
            call.archived?.let { put("archived", it) }
            call.project?.let { put("project", it) }
            if (call.clearProject) put("clear_project", true)
            call.noise?.let { put("noise", it) }
        }
        is DaemonCall.DeleteLink -> tagged("delete_link") {
            put("id", call.id)
        }
    }

    fun encodePrompt(prompt: Prompt): JsonObject = buildJsonObject {
        put("text", prompt.text)
        put(
            "pictures",
            buildJsonArray {
                for (pic in prompt.pictures) add(encodePicture(pic))
            },
        )
    }

    fun encodeDraft(draft: Draft): JsonObject = buildJsonObject {
        put("text", draft.prompt.text)
        put(
            "pictures",
            buildJsonArray {
                for (pic in draft.prompt.pictures) add(encodePicture(pic))
            },
        )
        if (draft.worktree != null) put("worktree", draft.worktree)
    }

    private fun encodePicture(picture: Picture): JsonObject = buildJsonObject {
        put("id", picture.id)
        put("width", picture.width)
        put("height", picture.height)
        put("bytes", picture.bytes)
    }

    private fun encodeThreadPlace(threadId: Long): JsonObject = buildJsonObject {
        put("thread", threadId)
    }

    private fun encodeAnswer(answer: Answer): JsonElement = when (answer) {
        Answer.Allow -> JsonPrimitive("allow")
        Answer.Deny -> JsonPrimitive("deny")
        is Answer.Choices -> buildJsonObject {
            put(
                "choices",
                buildJsonArray {
                    for (picks in answer.choices) {
                        add(buildJsonArray { for (item in picks) add(JsonPrimitive(item)) })
                    }
                },
            )
        }
    }

    fun decodeServerMsg(raw: String): ServerMsg? {
        val elem = runCatching { json.parseToJsonElement(raw) }.getOrNull() ?: return null
        return decodeServerMsg(elem)
    }

    fun decodeServerMsg(elem: JsonElement): ServerMsg {
        if (elem is JsonPrimitive && elem.isString) {
            return when (val s = elem.content) {
                "stopping" -> ServerMsg.Stopping
                "quick_replies_changed" -> ServerMsg.QuickRepliesChanged
                else -> ServerMsg.Ignored(s)
            }
        }
        val obj = elem.asObj() ?: return ServerMsg.Ignored("invalid")
        val (tag, value) = obj.entries.firstOrNull() ?: return ServerMsg.Ignored("empty")
        return when (tag) {
            "welcome" -> {
                val o = value.asObj() ?: return ServerMsg.Ignored(tag)
                ServerMsg.Welcome(
                    proto = o.int("proto") ?: 0,
                    build = o.str("build") ?: "",
                )
            }
            "refused" -> {
                val o = value.asObj() ?: return ServerMsg.Ignored(tag)
                ServerMsg.Refused(
                    proto = o.int("proto") ?: 0,
                    build = o.str("build") ?: "",
                    running = o.int("running") ?: 0,
                )
            }
            "reply" -> {
                val o = value.asObj() ?: return ServerMsg.Ignored(tag)
                val id = o.long("id") ?: return ServerMsg.Ignored(tag)
                val res = o["result"]?.asObj() ?: return ServerMsg.Ignored(tag)
                val parsed: CallResult<Reply> = when {
                    "Ok" in res -> CallResult.Ok(decodeReply(res.getValue("Ok")))
                    "Err" in res -> {
                        val err = res.getValue("Err").asObj()
                        CallResult.Err(
                            CallError(
                                code = err?.str("code") ?: "internal",
                                message = err?.str("message") ?: "Request failed.",
                            ),
                        )
                    }
                    else -> CallResult.Err(CallError("internal", "Unexpected daemon reply."))
                }
                ServerMsg.ReplyMsg(id, parsed)
            }
            "account" -> decodeAccount(value)?.let { ServerMsg.AccountMsg(it) } ?: ServerMsg.Ignored(tag)
            "project" -> decodeProject(value)?.let { ServerMsg.ProjectMsg(it) } ?: ServerMsg.Ignored(tag)
            "project_gone" -> value.asLong()?.let { ServerMsg.ProjectGone(it) } ?: ServerMsg.Ignored(tag)
            "thread" -> decodeThread(value)?.let { ServerMsg.ThreadMsg(it) } ?: ServerMsg.Ignored(tag)
            "draft" -> {
                val o = value.asObj() ?: return ServerMsg.Ignored(tag)
                val place = o["place"]?.asObj()
                val threadId = place?.long("thread")
                val draft = decodeDraft(o["prompt"])
                ServerMsg.DraftMsg(threadId, draft)
            }
            "off" -> {
                val arr = value.asArr().orEmpty().mapNotNull { it.asStr() }.toSet()
                ServerMsg.OffMsg(arr)
            }
            "change" -> decodeChange(value)?.let { ServerMsg.ChangeMsg(it) } ?: ServerMsg.Ignored(tag)
            "append" -> decodeAppend(value)?.let { ServerMsg.AppendMsg(it) } ?: ServerMsg.Ignored(tag)
            "link" -> decodeSavedLink(value)?.let { ServerMsg.LinkMsg(it) } ?: ServerMsg.Ignored(tag)
            "link_gone" -> value.asLong()?.let { ServerMsg.LinkGone(it) } ?: ServerMsg.Ignored(tag)
            "links_inbox" -> value.asLong()?.let { ServerMsg.LinksInbox(it) } ?: ServerMsg.Ignored(tag)
            else -> ServerMsg.Ignored(tag)
        }
    }

    fun decodeReply(elem: JsonElement): Reply {
        if (elem is JsonPrimitive && elem.isString) {
            return if (elem.content == "done") Reply.Done else Reply.Unknown(elem.content)
        }
        val obj = elem.asObj() ?: return Reply.Unknown("invalid")
        val (tag, value) = obj.entries.firstOrNull() ?: return Reply.Unknown("empty")
        return when (tag) {
            "shell" -> Reply.ShellReply(decodeShell(value))
            "opened" -> Reply.Opened(decodeTranscript(value))
            "older" -> Reply.Older(decodePage(value))
            "body" -> Reply.Body(value.asStr() ?: "")
            "draft" -> Reply.DraftReply(decodeDraft(value))
            "quick_replies" -> Reply.QuickReplies(
                value.asArr().orEmpty().mapNotNull { decodeQuickReply(it) },
            )
            "data" -> Reply.Data(value.asStr() ?: "")
            "heard" -> Reply.HeardReply(decodeHeard(value))
            "links" -> {
                val o = value.asObj()
                val list = o?.get("list")?.asArr().orEmpty().mapNotNull { decodeSavedLink(it) }
                Reply.LinksReply(list)
            }
            "link" -> decodeSavedLink(value)?.let { Reply.LinkReply(it) } ?: Reply.Unknown(tag)
            else -> Reply.Unknown(tag)
        }
    }

    fun decodeSavedLink(elem: JsonElement): SavedLink? {
        val o = elem.asObj() ?: return null
        val id = o.long("id") ?: return null
        return SavedLink(
            id = id,
            url = o.str("url") ?: "",
            canonical = o.str("canonical") ?: "",
            source = o.str("source") ?: "manual",
            title = o.str("title") ?: "",
            author = o.str("author") ?: "",
            body = o.str("body") ?: "",
            expandedUrls = o["expanded_urls"]?.asArr().orEmpty().mapNotNull { it.asStr() },
            note = o.str("note") ?: "",
            project = o.long("project"),
            summary = o.str("summary") ?: "",
            noise = o.bool("noise") ?: false,
            noiseReason = o.str("noise_reason") ?: "",
            contentSaved = o.bool("content_saved") ?: false,
            triaged = o.bool("triaged") ?: false,
            archived = o.bool("archived") ?: false,
            enriched = o.bool("enriched") ?: false,
            createdAt = o.long("created_at") ?: 0L,
            updatedAt = o.long("updated_at") ?: 0L,
            usedIn = o["used_in"]?.asArr().orEmpty().mapNotNull { it.asLong() },
        )
    }

    fun decodeShell(elem: JsonElement): Shell {
        val o = elem.asObj() ?: return Shell()
        return Shell(
            off = o["off"]?.asArr().orEmpty().mapNotNull { it.asStr() }.toSet(),
            accounts = o["accounts"]?.asArr().orEmpty().mapNotNull { decodeAccount(it) },
            projects = o["projects"]?.asArr().orEmpty().mapNotNull { decodeProject(it) },
            threads = o["threads"]?.asArr().orEmpty().mapNotNull { decodeThread(it) },
            linksInbox = o.long("links_inbox") ?: 0L,
        )
    }

    fun encodeShell(shell: Shell): JsonObject = buildJsonObject {
        put("off", buildJsonArray { shell.off.forEach { add(JsonPrimitive(it)) } })
        put("accounts", buildJsonArray { shell.accounts.forEach { add(encodeAccount(it)) } })
        put("projects", buildJsonArray { shell.projects.forEach { add(encodeProject(it)) } })
        put("threads", buildJsonArray { shell.threads.forEach { add(encodeThread(it)) } })
        put("links_inbox", shell.linksInbox)
    }

    fun decodeAccount(elem: JsonElement): Account? {
        val o = elem.asObj() ?: return null
        val id = o.long("id") ?: return null
        return Account(
            id = id,
            engine = o.str("engine") ?: "",
            agent = o.str("agent") ?: "",
            name = o.str("name") ?: "",
            present = o.bool("present") ?: true,
            used = o.bool("used"),
            limitedUntil = o.long("limited_until"),
        )
    }

    private fun encodeAccount(a: Account): JsonObject = buildJsonObject {
        put("id", a.id)
        put("engine", a.engine)
        put("agent", a.agent)
        put("name", a.name)
        put("present", a.present)
        if (a.used != null) put("used", a.used) else put("used", JsonNull)
        if (a.limitedUntil != null) put("limited_until", a.limitedUntil) else put("limited_until", JsonNull)
    }

    private fun decodeConfig(elem: JsonElement?): Config? {
        val o = elem?.asObj() ?: return null
        val account = o.long("account") ?: return null
        return Config(
            account = account,
            model = o.str("model"),
            effort = o.str("effort"),
            ultracode = o.bool("ultracode") ?: false,
            mode = o.str("mode"),
        )
    }

    private fun encodeConfig(c: Config): JsonObject = buildJsonObject {
        put("account", c.account)
        if (c.model != null) put("model", c.model) else put("model", JsonNull)
        if (c.effort != null) put("effort", c.effort) else put("effort", JsonNull)
        put("ultracode", c.ultracode)
        if (c.mode != null) put("mode", c.mode) else put("mode", JsonNull)
    }

    fun decodeProject(elem: JsonElement): Project? {
        val o = elem.asObj() ?: return null
        val id = o.long("id") ?: return null
        return Project(
            id = id,
            path = o.str("path") ?: "",
            name = o.str("name") ?: "",
            config = decodeConfig(o["config"]),
            inWorktree = o.bool("in_worktree"),
        )
    }

    private fun encodeProject(p: Project): JsonObject = buildJsonObject {
        put("id", p.id)
        put("path", p.path)
        put("name", p.name)
        if (p.config != null) put("config", encodeConfig(p.config)) else put("config", JsonNull)
        if (p.inWorktree != null) put("in_worktree", p.inWorktree) else put("in_worktree", JsonNull)
    }

    fun decodeThread(elem: JsonElement): ThreadInfo? {
        val o = elem.asObj() ?: return null
        val id = o.long("id") ?: return null
        val project = o.long("project") ?: return null
        val config = decodeConfig(o["config"]) ?: Config(account = 0)
        return ThreadInfo(
            id = id,
            project = project,
            title = o.str("title") ?: "",
            config = config,
            state = decodeState(o["state"]),
            since = o.long("since") ?: 0L,
            returned = o.long("returned") ?: 0L,
            unseen = o.bool("unseen") ?: false,
            worktree = decodeWorktree(o["worktree"]),
            elsewhere = decodeTree(o["elsewhere"]),
            closed = o.long("closed"),
            snoozed = o.long("snoozed"),
            highlights = o["highlights"]?.asArr().orEmpty().mapNotNull { h ->
                val ho = h.asObj() ?: return@mapNotNull null
                Highlight(at = ho.long("at") ?: 0L, text = ho.str("text") ?: "")
            },
            highlightsMore = o.int("highlights_more") ?: 0,
            suggestion = o["suggestion"]?.asObj()?.let { s ->
                val turn = s.long("turn") ?: return@let null
                val text = s.str("text") ?: return@let null
                Suggestion(turn, text)
            },
            openedBy = o.long("opened_by"),
        )
    }

    private fun encodeThread(t: ThreadInfo): JsonObject = buildJsonObject {
        put("id", t.id)
        put("project", t.project)
        put("title", t.title)
        put("config", encodeConfig(t.config))
        put("state", encodeState(t.state))
        put("since", t.since)
        put("returned", t.returned)
        put("unseen", t.unseen)
        if (t.worktree != null) {
            put(
                "worktree",
                buildJsonObject {
                    if (t.worktree.branch != null) put("branch", t.worktree.branch) else put("branch", JsonNull)
                    if (t.worktree.base != null) put("base", t.worktree.base) else put("base", JsonNull)
                    put("folder", t.worktree.folder)
                    put("removed", t.worktree.removed)
                },
            )
        } else {
            put("worktree", JsonNull)
        }
        if (t.elsewhere != null) {
            put(
                "elsewhere",
                buildJsonObject {
                    put("folder", t.elsewhere.folder)
                    if (t.elsewhere.branch != null) put("branch", t.elsewhere.branch) else put("branch", JsonNull)
                    put("gone", t.elsewhere.gone)
                },
            )
        } else {
            put("elsewhere", JsonNull)
        }
        if (t.closed != null) put("closed", t.closed) else put("closed", JsonNull)
        if (t.snoozed != null) put("snoozed", t.snoozed) else put("snoozed", JsonNull)
        put(
            "highlights",
            buildJsonArray {
                for (h in t.highlights) {
                    add(buildJsonObject { put("at", h.at); put("text", h.text) })
                }
            },
        )
        put("highlights_more", t.highlightsMore)
        if (t.suggestion != null) {
            put(
                "suggestion",
                buildJsonObject {
                    put("turn", t.suggestion.turn)
                    put("text", t.suggestion.text)
                },
            )
        }
        if (t.openedBy != null) put("opened_by", t.openedBy)
    }

    private fun decodeState(elem: JsonElement?): ThreadState {
        if (elem == null) return ThreadState.Idle
        if (elem is JsonPrimitive && elem.isString) {
            return when (val s = elem.content) {
                "approval" -> ThreadState.Approval
                "question" -> ThreadState.Question
                "working" -> ThreadState.Working
                "background" -> ThreadState.Background
                "failed" -> ThreadState.Failed
                "idle" -> ThreadState.Idle
                else -> ThreadState.Unknown(s)
            }
        }
        val o = elem.asObj() ?: return ThreadState.Idle
        val (tag, value) = o.entries.firstOrNull() ?: return ThreadState.Idle
        return when (tag) {
            "limited" -> ThreadState.Limited(value.asObj()?.long("until"))
            else -> ThreadState.Unknown(tag)
        }
    }

    private fun encodeState(state: ThreadState): JsonElement = when (state) {
        ThreadState.Approval -> JsonPrimitive("approval")
        ThreadState.Question -> JsonPrimitive("question")
        ThreadState.Working -> JsonPrimitive("working")
        ThreadState.Background -> JsonPrimitive("background")
        is ThreadState.Limited -> tagged("limited") {
            if (state.until != null) put("until", state.until) else put("until", JsonNull)
        }
        ThreadState.Failed -> JsonPrimitive("failed")
        ThreadState.Idle -> JsonPrimitive("idle")
        is ThreadState.Unknown -> JsonPrimitive(state.name)
    }

    private fun decodeWorktree(elem: JsonElement?): Worktree? {
        val o = elem?.asObj() ?: return null
        return Worktree(
            branch = o.str("branch"),
            base = o.str("base"),
            folder = o.str("folder") ?: "",
            removed = o.bool("removed") ?: false,
        )
    }

    private fun decodeTree(elem: JsonElement?): Tree? {
        val o = elem?.asObj() ?: return null
        return Tree(
            folder = o.str("folder") ?: "",
            branch = o.str("branch"),
            gone = o.bool("gone") ?: false,
        )
    }

    fun decodePrompt(elem: JsonElement?): Prompt {
        val o = elem?.asObj() ?: return Prompt()
        return Prompt(
            text = o.str("text") ?: "",
            pictures = o["pictures"]?.asArr().orEmpty().mapNotNull { decodePicture(it) },
        )
    }

    fun decodeDraft(elem: JsonElement?): Draft {
        val o = elem?.asObj() ?: return Draft()
        return Draft(
            prompt = decodePrompt(o),
            worktree = o.bool("worktree"),
        )
    }

    private fun decodePicture(elem: JsonElement?): Picture? {
        val o = elem?.asObj() ?: return null
        val id = o.str("id") ?: return null
        return Picture(
            id = id,
            width = o.int("width") ?: 0,
            height = o.int("height") ?: 0,
            bytes = o.long("bytes") ?: 0L,
        )
    }

    private fun decodeQuickReply(elem: JsonElement): QuickReply? {
        val o = elem.asObj() ?: return null
        return QuickReply(
            norm = o.str("norm") ?: return null,
            text = o.str("text") ?: return null,
            pinned = o.bool("pinned") ?: false,
        )
    }

    private fun decodeHeard(elem: JsonElement): Heard {
        val o = elem.asObj() ?: return Heard("")
        val text = o.str("text") ?: ""
        val translated = o["translated"]?.asObj()
        val err = translated?.get("Err")?.asStr()
        return Heard(text = text, translationError = err)
    }

    fun decodeTranscript(elem: JsonElement): Transcript {
        val o = elem.asObj() ?: return Transcript()
        return Transcript(
            page = decodePage(o["page"]),
            live = decodeLive(o["live"]),
        )
    }

    fun decodePage(elem: JsonElement?): Page {
        val o = elem?.asObj() ?: return Page()
        return Page(
            turns = o["turns"]?.asArr().orEmpty().mapNotNull { decodeTurn(it) },
            items = o["items"]?.asArr().orEmpty().mapNotNull { decodeItem(it) },
            more = o.long("more"),
        )
    }

    fun decodeChange(elem: JsonElement): Change? {
        val o = elem.asObj() ?: return null
        val thread = o.long("thread") ?: return null
        return Change(
            thread = thread,
            turns = o["turns"]?.asArr().orEmpty().mapNotNull { decodeTurn(it) },
            items = o["items"]?.asArr().orEmpty().mapNotNull { decodeItem(it) },
            removed = o["removed"]?.asArr().orEmpty().mapNotNull { it.asLong() },
            live = o["live"]?.takeUnless { it is JsonNull }?.let { decodeLive(it) },
        )
    }

    fun decodeAppend(elem: JsonElement): Append? {
        val o = elem.asObj() ?: return null
        return Append(
            thread = o.long("thread") ?: return null,
            item = o.long("item") ?: return null,
            at = o.long("at") ?: return null,
            text = o.str("text") ?: "",
        )
    }

    private fun decodeTurn(elem: JsonElement): Turn? {
        val o = elem.asObj() ?: return null
        return Turn(
            id = o.long("id") ?: return null,
            account = o.long("account"),
            byAgent = o.bool("by_agent") ?: false,
            at = o.long("at") ?: 0L,
            end = o["end"]?.asObj()?.let { e ->
                TurnEnd(
                    at = e.long("at") ?: 0L,
                    outcome = decodeOutcome(e["outcome"]),
                )
            },
        )
    }

    private fun decodeOutcome(elem: JsonElement?): Outcome {
        if (elem is JsonPrimitive && elem.isString) {
            return when (val s = elem.content) {
                "completed" -> Outcome.Completed
                "stopped" -> Outcome.Stopped
                else -> Outcome.Unknown(s)
            }
        }
        val o = elem?.asObj() ?: return Outcome.Unknown("invalid")
        val (tag, value) = o.entries.firstOrNull() ?: return Outcome.Unknown("empty")
        return when (tag) {
            "failed" -> Outcome.Failed(decodeFailure(value))
            else -> Outcome.Unknown(tag)
        }
    }

    private fun decodeFailure(elem: JsonElement?): Failure {
        if (elem is JsonPrimitive && elem.isString) {
            return when (val s = elem.content) {
                "no_session" -> Failure.NoSession
                "session_lost" -> Failure.SessionLost
                "daemon_stopped" -> Failure.DaemonStopped
                else -> Failure.Unknown(s)
            }
        }
        val o = elem?.asObj() ?: return Failure.Unknown("invalid")
        val (tag, value) = o.entries.firstOrNull() ?: return Failure.Unknown("empty")
        val v = value.asObj()
        return when (tag) {
            "no_program" -> Failure.NoProgram(v?.str("path") ?: "")
            "no_folder" -> Failure.NoFolder(v?.str("path") ?: "")
            "signed_out" -> Failure.SignedOut(v?.str("command") ?: "")
            "limit" -> Failure.Limit(v?.str("name") ?: "limit", v?.long("until"))
            "exited" -> Failure.Exited(v?.int("code"), v?.int("signal"), v?.str("error") ?: "")
            "agent" -> Failure.Agent(v?.str("message") ?: "")
            else -> Failure.Unknown(tag)
        }
    }

    private fun decodeItem(elem: JsonElement): Item? {
        val o = elem.asObj() ?: return null
        return Item(
            id = o.long("id") ?: return null,
            turn = o.long("turn"),
            at = o.long("at") ?: 0L,
            ended = o.long("ended"),
            status = o.str("status") ?: "done",
            content = decodeContent(o["content"]),
            parts = o["parts"]?.asArr().orEmpty().mapNotNull { decodePart(it) },
        )
    }

    private fun decodeContent(elem: JsonElement?): Content {
        val o = elem?.asObj() ?: return Content.Unknown("invalid")
        val (tag, value) = o.entries.firstOrNull() ?: return Content.Unknown("empty")
        return when (tag) {
            "user" -> Content.User(decodePrompt(value))
            "text" -> Content.Text(value.asStr() ?: "")
            "thinking" -> Content.Thinking(value.asStr() ?: "")
            "tool" -> decodeTool(value)?.let { Content.ToolCall(it) } ?: Content.Unknown(tag)
            "notice" -> Content.NoticeItem(decodeNotice(value))
            else -> Content.Unknown(tag)
        }
    }

    private fun decodeTool(elem: JsonElement): Tool? {
        val o = elem.asObj() ?: return null
        return Tool(
            name = o.str("name") ?: "",
            kind = o.str("kind") ?: "other",
            label = o.str("label") ?: "",
            detail = o.str("detail") ?: "",
            note = o.str("note") ?: "",
            changed = o["changed"]?.asObj()?.let { c ->
                Changed(added = c.int("added") ?: 0, removed = c.int("removed") ?: 0)
            },
            outside = o["outside"]?.asObj()?.let { out ->
                Outside(
                    engine = out.str("engine") ?: "",
                    account = out.long("account"),
                    thread = out.long("thread"),
                )
            },
        )
    }

    private fun decodeNotice(elem: JsonElement): Notice {
        val o = elem.asObj() ?: return Notice.Unknown("invalid")
        val (tag, value) = o.entries.firstOrNull() ?: return Notice.Unknown("empty")
        val v = value.asObj()
        return when (tag) {
            "compacted" -> Notice.Compacted(v?.long("before"), v?.long("after"))
            "switched" -> Notice.Switched(v?.long("from") ?: 0L, v?.long("to") ?: 0L)
            "said" -> Notice.Said(v?.bool("warning") ?: false, v?.str("text") ?: "")
            else -> Notice.Unknown(tag)
        }
    }

    private fun decodePart(elem: JsonElement): Part? {
        val o = elem.asObj() ?: return null
        return Part(
            format = decodePartFormat(o["format"]),
            before = o.long("before") ?: 0L,
            bytes = o.long("bytes") ?: 0L,
            total = o.long("total") ?: 0L,
            file = o.str("file"),
            picture = o["picture"]?.asObj()?.let { decodeLook(it) },
        )
    }

    private fun decodePartFormat(elem: JsonElement?): PartFormat {
        if (elem is JsonPrimitive && elem.isString) {
            return when (elem.content) {
                "command" -> PartFormat.Command
                "output" -> PartFormat.Output
                "diff" -> PartFormat.Diff
                "markdown" -> PartFormat.Markdown
                else -> PartFormat.Plain
            }
        }
        val o = elem?.asObj() ?: return PartFormat.Plain
        val (tag, value) = o.entries.firstOrNull() ?: return PartFormat.Plain
        return when (tag) {
            "source" -> PartFormat.Source(value.asObj()?.int("from") ?: 1)
            else -> PartFormat.Plain
        }
    }

    private fun decodeLook(o: JsonObject): Look {
        val kept = o["kept"]?.asObj()
        val pic = kept?.get("Ok")?.let { decodePicture(it) }
        val err = kept?.get("Err")?.asStr()
        val orig = o["original"]?.asObj()?.let {
            Original(it.int("width") ?: 0, it.int("height") ?: 0, it.long("bytes") ?: 0L)
        }
        return Look(picture = pic, error = err, file = o.str("file"), original = orig)
    }

    private fun decodeLive(elem: JsonElement?): Live {
        val o = elem?.asObj() ?: return Live()
        return Live(
            activity = decodeActivity(o["activity"]),
            pending = o["pending"]?.asArr().orEmpty().mapNotNull { p ->
                val po = p.asObj() ?: return@mapNotNull null
                Pending(
                    request = po.str("request") ?: return@mapNotNull null,
                    prompt = decodePrompt(po["prompt"]),
                    state = po.str("state") ?: "waiting",
                )
            },
            asks = o["asks"]?.asArr().orEmpty().mapNotNull { a ->
                val ao = a.asObj() ?: return@mapNotNull null
                OpenAsk(
                    id = ao.long("id") ?: return@mapNotNull null,
                    ask = decodeAsk(ao["ask"]),
                )
            },
            background = o["background"]?.asArr().orEmpty().mapNotNull { it.asStr() },
            sessions = o["sessions"]?.asArr().orEmpty().mapNotNull { it.asLong() },
        )
    }

    private fun decodeActivity(elem: JsonElement?): Activity {
        if (elem == null) return Activity.Resting
        if (elem is JsonPrimitive && elem.isString) {
            return when (val s = elem.content) {
                "resting" -> Activity.Resting
                "starting" -> Activity.Starting
                "working" -> Activity.Working
                "compacting" -> Activity.Compacting
                else -> Activity.Unknown(s)
            }
        }
        val o = elem.asObj() ?: return Activity.Resting
        val (tag, value) = o.entries.firstOrNull() ?: return Activity.Resting
        val v = value.asObj()
        return when (tag) {
            "retrying" -> Activity.Retrying(
                attempt = v?.int("attempt") ?: 1,
                of = v?.int("of") ?: 0,
                at = v?.long("at") ?: 0L,
                why = v?.str("why") ?: "",
            )
            "stopping" -> Activity.Stopping(since = v?.long("since") ?: 0L)
            else -> Activity.Unknown(tag)
        }
    }

    private fun decodeAsk(elem: JsonElement?): Ask {
        val o = elem?.asObj() ?: return Ask.Unknown("invalid")
        val (tag, value) = o.entries.firstOrNull() ?: return Ask.Unknown("empty")
        return when (tag) {
            "approval" -> {
                val v = value.asObj()
                Ask.Approval(
                    title = v?.str("title") ?: "",
                    subject = v?.str("subject") ?: "",
                    reason = v?.str("reason") ?: "",
                )
            }
            "questions" -> Ask.Questions(
                value.asArr().orEmpty().mapNotNull { q ->
                    val qo = q.asObj() ?: return@mapNotNull null
                    Question(
                        header = qo.str("header") ?: "",
                        text = qo.str("text") ?: "",
                        multi = qo.bool("multi") ?: false,
                        choicesOnly = qo.bool("choices_only") ?: false,
                        choices = qo["choices"]?.asArr().orEmpty().mapNotNull { c ->
                            val co = c.asObj() ?: return@mapNotNull null
                            Choice(
                                label = co.str("label") ?: "",
                                text = co.str("text") ?: "",
                                preview = co.str("preview"),
                            )
                        },
                    )
                },
            )
            else -> Ask.Unknown(tag)
        }
    }

    private inline fun tagged(name: String, block: kotlinx.serialization.json.JsonObjectBuilder.() -> Unit): JsonObject =
        buildJsonObject { put(name, buildJsonObject(block)) }

    private fun JsonElement.asObj(): JsonObject? = this as? JsonObject
    private fun JsonElement.asArr(): JsonArray? = this as? JsonArray
    private fun JsonElement.asStr(): String? = (this as? JsonPrimitive)?.takeIf { it !is JsonNull }?.contentOrNull
    private fun JsonElement.asLong(): Long? = (this as? JsonPrimitive)?.longOrNull
    private fun JsonObject.str(key: String): String? = this[key]?.asStr()
    private fun JsonObject.long(key: String): Long? = (this[key] as? JsonPrimitive)?.longOrNull
    private fun JsonObject.int(key: String): Int? = (this[key] as? JsonPrimitive)?.intOrNull
    private fun JsonObject.bool(key: String): Boolean? = (this[key] as? JsonPrimitive)?.booleanOrNull
}
