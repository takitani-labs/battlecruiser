package com.takitanilabs.battlecruiser

import com.takitanilabs.battlecruiser.proto.Activity
import com.takitanilabs.battlecruiser.data.LinkQueueStore
import com.takitanilabs.battlecruiser.data.QueuedLink
import com.takitanilabs.battlecruiser.data.SharedLinkParser
import java.io.File
import com.takitanilabs.battlecruiser.proto.Answer
import com.takitanilabs.battlecruiser.proto.Ask
import com.takitanilabs.battlecruiser.proto.CallResult
import com.takitanilabs.battlecruiser.proto.Content
import com.takitanilabs.battlecruiser.proto.DaemonCall
import com.takitanilabs.battlecruiser.proto.Draft
import com.takitanilabs.battlecruiser.proto.Failure
import com.takitanilabs.battlecruiser.proto.Notice
import com.takitanilabs.battlecruiser.proto.Outcome
import com.takitanilabs.battlecruiser.proto.PartFormat
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.proto.Prompt
import com.takitanilabs.battlecruiser.proto.Protocol
import com.takitanilabs.battlecruiser.proto.Reply
import com.takitanilabs.battlecruiser.proto.ServerMsg
import com.takitanilabs.battlecruiser.proto.ThreadState
import com.takitanilabs.battlecruiser.proto.WireCodec
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WireCodecTest {
    @Test
    fun encodesHelloAndCallsMatchingRustSerde() {
        val hello = WireCodec.encodeHello(Protocol.PROTO, "android-0.3.2", "abc123")
        assertEquals("""{"hello":{"proto":${Protocol.PROTO},"build":"android-0.3.2","secret":"abc123"}}""", hello)

        assertEquals("""{"call":{"id":1,"call":"watch"}}""", WireCodec.encodeCall(1, DaemonCall.Watch))
        assertEquals("""{"call":{"id":2,"call":{"open":{"thread":42}}}}""", WireCodec.encodeCall(2, DaemonCall.Open(42)))
        assertEquals("""{"call":{"id":3,"call":{"stop":{"thread":42,"force":false}}}}""", WireCodec.encodeCall(3, DaemonCall.Stop(42)))
        assertEquals(
            """{"call":{"id":4,"call":{"answer":{"thread":42,"ask":9,"answer":"allow"}}}}""",
            WireCodec.encodeCall(4, DaemonCall.AnswerAsk(42, 9, Answer.Allow)),
        )
        assertEquals(
            """{"call":{"id":5,"call":{"answer":{"thread":42,"ask":9,"answer":{"choices":[["Yes"],["A","B"]]}}}}}""",
            WireCodec.encodeCall(5, DaemonCall.AnswerAsk(42, 9, Answer.Choices(listOf(listOf("Yes"), listOf("A", "B"))))),
        )
        assertEquals(
            """{"call":{"id":6,"call":{"draft":{"place":{"thread":10}}}}}""",
            WireCodec.encodeCall(6, DaemonCall.GetDraft(10)),
        )
        val save = WireCodec.encodeCall(
            7,
            DaemonCall.SaveDraft(
                thread = 10,
                was = Prompt(text = "old"),
                prompt = Draft(prompt = Prompt(text = "new", pictures = listOf(Picture("a".repeat(64), 100, 200, 1234)))),
            ),
        )
        assertTrue(save.contains(""""save_draft":{"place":{"thread":10}"""))
        assertTrue(save.contains(""""text":"new""""))
    }

    @Test
    fun decodesWelcomeRefusedStoppingAndPushMessages() {
        val welcome = WireCodec.decodeServerMsg("""{"welcome":{"proto":38,"build":"b1"}}""")
        assertEquals(ServerMsg.Welcome(38, "b1"), welcome)

        val refused = WireCodec.decodeServerMsg("""{"refused":{"proto":39,"build":"b2","running":2}}""")
        assertEquals(ServerMsg.Refused(39, "b2", 2), refused)

        assertEquals(ServerMsg.Stopping, WireCodec.decodeServerMsg(""""stopping""""))
        assertEquals(ServerMsg.QuickRepliesChanged, WireCodec.decodeServerMsg(""""quick_replies_changed""""))

        val off = WireCodec.decodeServerMsg("""{"off":["dictation","quick_replies"]}""") as ServerMsg.OffMsg
        assertEquals(setOf("dictation", "quick_replies"), off.features)

        val threadMsg = WireCodec.decodeServerMsg(
            """{"thread":{"id":7,"project":2,"title":"Fix build","config":{"account":1,"model":null,"effort":null},"state":{"limited":{"until":9999}},"since":100,"returned":200,"unseen":true,"worktree":{"branch":"fix/bug","base":"master","folder":"/repo-wt","removed":false},"elsewhere":null,"closed":null,"snoozed":null,"highlights":[{"at":150,"text":"Ran tests"}],"highlights_more":2,"suggestion":{"turn":5,"text":"Ship it"}}}""",
        ) as ServerMsg.ThreadMsg
        assertEquals(7L, threadMsg.thread.id)
        assertEquals(ThreadState.Limited(9999L), threadMsg.thread.state)
        assertEquals("fix/bug", threadMsg.thread.branch)

        // v40 links messages decode into typed ServerMsg and Shell.linksInbox.
        assertEquals(ServerMsg.LinksInbox(3L), WireCodec.decodeServerMsg("""{"links_inbox":3}"""))
        assertEquals(ServerMsg.LinkGone(9L), WireCodec.decodeServerMsg("""{"link_gone":9}"""))
        val linkPush = WireCodec.decodeServerMsg(
            """{"link":{"id":12,"url":"https://x.com/user/status/1","canonical":"https://x.com/user/status/1","source":"phone","title":"Great thread","author":"@user","body":"Details here","note":"check later","project":4,"summary":"Summary","noise":false,"content_saved":true,"triaged":true,"archived":false,"enriched":true,"created_at":1000,"updated_at":2000,"used_in":[7]}}""",
        ) as ServerMsg.LinkMsg
        assertEquals(12L, linkPush.link.id)
        assertEquals("phone", linkPush.link.source)
        assertEquals(4L, linkPush.link.project)
        assertTrue(linkPush.link.contentSaved)
        assertEquals(listOf(7L), linkPush.link.usedIn)

        val shellV40 = WireCodec.decodeServerMsg(
            """{"reply":{"id":1,"result":{"Ok":{"shell":{"off":["links"],"accounts":[],"projects":[],"threads":[],"links_inbox":4}}}}}""",
        ) as ServerMsg.ReplyMsg
        assertTrue(shellV40.result is CallResult.Ok)
        val shell = ((shellV40.result as CallResult.Ok).value as Reply.ShellReply).shell
        assertEquals(setOf("links"), shell.off)
        assertEquals(4L, shell.linksInbox)

        assertEquals("""{"call":{"id":8,"call":"links"}}""", WireCodec.encodeCall(8, DaemonCall.Links))
        assertEquals(
            """{"call":{"id":9,"call":{"save_link":{"url":"https://x.com/a/status/1","note":"idea","source":"phone","project":2}}}}""",
            WireCodec.encodeCall(9, DaemonCall.SaveLink(url = "https://x.com/a/status/1", note = "idea", source = "phone", project = 2L)),
        )
        assertEquals(
            """{"call":{"id":10,"call":{"update_link":{"id":12,"archived":true}}}}""",
            WireCodec.encodeCall(10, DaemonCall.UpdateLink(id = 12L, archived = true)),
        )
        assertEquals(
            """{"call":{"id":11,"call":{"delete_link":{"id":12}}}}""",
            WireCodec.encodeCall(11, DaemonCall.DeleteLink(id = 12L)),
        )

        val xShare = SharedLinkParser.parse(null, "Look at this post https://x.com/user/status/999?s=20.", null)
        assertEquals("https://x.com/user/status/999?s=20", xShare.url)
        assertEquals("Look at this post", xShare.note)
        val cleanX = SharedLinkParser.parse(null, "https://x.com/user/status/999?s=20", "https://x.com/user/status/999?s=20")
        assertEquals("https://x.com/user/status/999?s=20", cleanX.url)
        assertEquals("", cleanX.title)
        assertEquals("", cleanX.note)

        val tmpFile = File.createTempFile("bc-link-queue-", ".json")
        tmpFile.delete()
        try {
            val q1 = LinkQueueStore(tmpFile)
            assertEquals(0, q1.count())
            q1.enqueue(QueuedLink(url = "https://x.com/a/status/1", note = "later", source = "phone", project = 3L))
            assertEquals(1, q1.count())
            val q2 = LinkQueueStore(tmpFile)
            assertEquals(1, q2.count())
            assertEquals("https://x.com/a/status/1", q2.all().first().url)
            assertEquals(3L, q2.all().first().project)
            q2.remove(q2.all().first())
            assertFalse(tmpFile.exists())
        } finally {
            tmpFile.delete()
        }
        assertEquals("Ship it", threadMsg.thread.suggestion?.text)
        assertEquals("Ran tests", threadMsg.thread.highlights.first().text)
    }

    @Test
    fun decodesOpenedTranscriptWithAllContentFailureAndAskVariants() {
        val raw = """
        {
          "reply": {
            "id": 11,
            "result": {
              "Ok": {
                "opened": {
                  "page": {
                    "more": 5,
                    "turns": [
                      {"id": 10, "account": 1, "by_agent": false, "at": 1000, "end": {"at": 4500, "outcome": "completed"}},
                      {"id": 20, "account": 1, "by_agent": true, "at": 5000, "end": {"at": 7000, "outcome": {"failed": {"exited": {"code": 1, "signal": null, "error": "boom"}}}}}
                    ],
                    "items": [
                      {"id": 11, "turn": 10, "at": 1000, "ended": 1000, "status": "done", "content": {"user": {"text": "hi", "pictures": []}}, "parts": []},
                      {"id": 12, "turn": 10, "at": 1100, "ended": 2000, "status": "done", "content": {"tool": {"name": "Bash", "kind": "command", "label": "Run tests", "detail": "cargo test", "note": "ok", "changed": {"added": 4, "removed": 1}}}, "parts": [
                        {"format": {"source": {"from": 12}}, "before": 0, "bytes": 50, "total": 100, "file": "/a.rs"},
                        {"format": "plain", "before": 0, "bytes": 0, "total": 0, "file": null, "picture": {"kept": {"Ok": {"id": "${"0".repeat(64)}", "width": 800, "height": 600, "bytes": 2048}}, "file": "/img.png"}}
                      ]},
                      {"id": 13, "turn": 10, "at": 2100, "ended": 4500, "status": "done", "content": {"text": "All **good**"}, "parts": []},
                      {"id": 14, "turn": 10, "at": 4500, "ended": 4500, "status": "done", "content": {"notice": {"compacted": {"before": 120000, "after": 15000}}}, "parts": []}
                    ]
                  },
                  "live": {
                    "activity": {"retrying": {"attempt": 2, "of": 5, "at": 9000, "why": "rate limit"}},
                    "pending": [],
                    "asks": [
                      {"id": 30, "ask": {"approval": {"title": "Run command", "subject": "rm -rf build", "reason": "clean"}}},
                      {"id": 31, "ask": {"questions": [{"header": "Target", "text": "Pick one", "multi": true, "choices_only": false, "choices": [{"label": "A", "text": "Alpha", "preview": "code"}]}]}}
                    ],
                    "background": ["dev server"],
                    "sessions": [1]
                  }
                }
              }
            }
          }
        }
        """.trimIndent()

        val msg = WireCodec.decodeServerMsg(raw) as ServerMsg.ReplyMsg
        assertEquals(11L, msg.id)
        val ok = msg.result as CallResult.Ok
        val opened = (ok.value as Reply.Opened).transcript
        assertEquals(5L, opened.page.more)
        assertEquals(2, opened.page.turns.size)
        assertEquals(Outcome.Completed, opened.page.turns[0].end?.outcome)
        assertEquals(Outcome.Failed(Failure.Exited(1, null, "boom")), opened.page.turns[1].end?.outcome)
        assertEquals(4, opened.page.items.size)

        val toolItem = opened.page.items[1]
        assertTrue(toolItem.content is Content.ToolCall)
        assertEquals(PartFormat.Source(12), toolItem.parts[0].format)
        assertNotNull(toolItem.parts[1].picture?.picture)
        assertEquals("/img.png", toolItem.parts[1].picture?.file)

        val notice = (opened.page.items[3].content as Content.NoticeItem).notice as Notice.Compacted
        assertEquals(120_000L, notice.before)
        assertEquals(15_000L, notice.after)

        assertEquals(Activity.Retrying(2, 5, 9000L, "rate limit"), opened.live.activity)
        assertEquals(2, opened.live.asks.size)
        assertTrue(opened.live.asks[0].ask is Ask.Approval)
        val q = (opened.live.asks[1].ask as Ask.Questions).questions.single()
        assertTrue(q.multi)
        assertFalse(q.choicesOnly)
        assertEquals("code", q.choices.single().preview)
    }

    @Test
    fun handlesErrReplyAndUnknownFutureVariantsGracefully() {
        val err = WireCodec.decodeServerMsg("""{"reply":{"id":9,"result":{"Err":{"code":"gone","message":"Already answered."}}}}""") as ServerMsg.ReplyMsg
        val errVal = err.result as CallResult.Err
        assertEquals("gone", errVal.error.code)
        assertEquals("Already answered.", errVal.error.message)

        val future = WireCodec.decodeServerMsg("""{"brand_new_event":{"x":1}}""")
        assertTrue(future is ServerMsg.Ignored)

        val heard = WireCodec.decodeServerMsg("""{"reply":{"id":12,"result":{"Ok":{"heard":{"text":"hello world","translated":{"Err":"ollama offline"}}}}}}""") as ServerMsg.ReplyMsg
        val heardReply = ((heard.result as CallResult.Ok).value as Reply.HeardReply).heard
        assertEquals("hello world", heardReply.text)
        assertEquals("ollama offline", heardReply.translationError)

        val heardOk = WireCodec.decodeServerMsg("""{"reply":{"id":13,"result":{"Ok":{"heard":{"text":"ok","translated":{"Ok":null}}}}}}""") as ServerMsg.ReplyMsg
        val heardOkVal = ((heardOk.result as CallResult.Ok).value as Reply.HeardReply).heard
        assertNull(heardOkVal.translationError)
    }

    @Test
    fun encodesTheCallsThatPutAThreadAway() {
        assertEquals("""{"call":{"id":1,"call":{"snooze_thread":{"thread":42}}}}""", WireCodec.encodeCall(1, DaemonCall.SnoozeThread(42)))
        assertEquals("""{"call":{"id":2,"call":{"unsnooze_thread":{"thread":42}}}}""", WireCodec.encodeCall(2, DaemonCall.UnsnoozeThread(42)))
        assertEquals(
            """{"call":{"id":3,"call":{"close_thread":{"thread":42,"stop":false}}}}""",
            WireCodec.encodeCall(3, DaemonCall.CloseThread(42, stop = false)),
        )
        assertEquals(
            """{"call":{"id":4,"call":{"close_thread":{"thread":42,"stop":true}}}}""",
            WireCodec.encodeCall(4, DaemonCall.CloseThread(42, stop = true)),
        )
    }

    private fun threadJson(extra: String) =
        """{"id":7,"project":2,"title":"Fix build","config":{"account":1,"model":"opus","effort":"high","mode":"plan"},"state":"working","since":100,"returned":200,"unseen":true,"worktree":{"branch":"fix/bug","base":"master","folder":"/repo-wt","removed":false},"elsewhere":{"folder":"/other","branch":"other"},"highlights":[{"at":150,"text":"Ran tests"},{"at":160,"text":"Wrote docs"}],"highlights_more":2,"suggestion":{"turn":5,"text":"Ship it"},"opened_by":3$extra}"""

    @Test
    fun readsSnoozedFromShellsAndEvents() {
        val cases = mapOf(
            "" to null,
            ""","snoozed":null""" to null,
            ""","snoozed":1750000000123""" to 1_750_000_000_123L,
        )
        for ((extra, snoozed) in cases) {
            val event = WireCodec.decodeServerMsg("""{"thread":${threadJson(extra)}}""") as ServerMsg.ThreadMsg
            val shell = WireCodec.decodeShell(
                WireCodec.json.parseToJsonElement("""{"off":[],"accounts":[],"projects":[],"threads":[${threadJson(extra)}]}"""),
            )
            for (thread in listOf(event.thread, shell.threads.single())) {
                assertEquals(extra, snoozed, thread.snoozed)
                assertEquals(extra, snoozed == null, thread.isOpen)
                assertEquals(3L, thread.openedBy)
            }
        }
    }

    @Test
    fun theCachedShellIsTheOneThatWasSaved() {
        val raw = """{"off":["links"],"accounts":[{"id":1,"engine":"claude","agent":"Claude","name":"work","present":true,"used":true,"limited_until":9}],"projects":[{"id":2,"path":"/srv/repo","name":"repo","config":{"account":1}}],"threads":[${threadJson(""","snoozed":55,"closed":null""")},${threadJson(""","snoozed":55,"closed":66""").replace(""""id":7""", """"id":8""")},${threadJson("").replace(""""id":7""", """"id":9""").replace(""""state":"working"""", """"state":{"limited":{"until":77}}""")}],"links_inbox":4}"""
        val shell = WireCodec.decodeShell(WireCodec.json.parseToJsonElement(raw))
        val again = WireCodec.decodeShell(WireCodec.json.parseToJsonElement(WireCodec.encodeShell(shell).toString()))
        assertEquals(shell, again)
        assertEquals(listOf(55L, 55L, null), again.threads.map { it.snoozed })
        assertEquals(listOf(null, 66L, null), again.threads.map { it.closed })
        assertEquals(listOf(3L, 3L, 3L), again.threads.map { it.openedBy })
        assertEquals(2, again.threads.first().highlights.size)
        assertEquals(2, again.threads.first().highlightsMore)
        assertEquals("Ship it", again.threads.first().suggestion?.text)
        assertEquals("other", again.threads.first().branch)
    }
}
