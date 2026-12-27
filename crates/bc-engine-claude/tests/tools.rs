#![cfg(test)]

mod common;
#[path = "tools/pictures.rs"]
mod pictures;

use bc_engine::{Cx, Engine, Event, Key, NewPart, Protocol};
use bc_engine_claude::Claude;
use bc_proto::{Changed, Content, Format, Sort, Status, Tool};
use serde_json::{Value, json};

fn feed(wire: &mut dyn Protocol, frame: Value) -> Vec<Event> {
    let mut cx = Cx::default();
    wire.line(&serde_json::to_vec(&frame).unwrap(), &mut cx);
    assert!(cx.lines.is_empty());
    cx.events
}

fn call(name: &str, id: &str, input: Value) -> Value {
    json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":id,"name":name,"input":input}]}})
}

fn result(content: Value, data: Value) -> Value {
    json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t","content":content}]},"tool_use_result":data})
}

fn tool(name: &str, input: Value, content: Value, data: Value) -> (Tool, Vec<NewPart>) {
    let mut wire = common::wire();
    feed(wire.as_mut(), call(name, "t", input));
    let mut events = feed(wire.as_mut(), result(content, data));
    let Some(Event::Item {
        status: Status::Done,
        content: Content::Tool(t),
        parts: Some(parts),
        ..
    }) = events.pop()
    else {
        panic!("missing tool result for {name}")
    };
    (t, parts)
}

#[test]
fn bash_images_output_and_error_codes() {
    let (row, parts) = tool(
        "Bash",
        json!({"command":"\nrun\nsecond","description":"é".repeat(300)}),
        json!("ignored"),
        json!({"stdout":"a\rxy\u{1b}[0m","stderr":"warn","returnCodeInterpretation":"No Match"}),
    );
    assert_eq!(row.label, format!("{}…", "é".repeat(200)));
    assert_eq!(row.detail, "run");
    assert_eq!(row.note, "no match");
    assert_eq!(parts[0].text, "\nrun\nsecond");
    assert_eq!(parts[1].text, "xy\nwarn");
    let (_, parts) = tool(
        "Bash",
        json!({"command":"image"}),
        json!("ignored"),
        json!({"stdout":"ignored","isImage":true}),
    );
    assert_eq!(parts.len(), 1);
    let mut wire = common::wire();
    feed(wire.as_mut(), call("Bash", "t", json!({"command":"go"})));
    let mut frame = result(
        json!("Error: Exit code 123456789012345678901\n\u{1b}[1merror"),
        Value::Null,
    );
    frame["message"]["content"][0]["is_error"] = json!(true);
    let events = feed(wire.as_mut(), frame);
    assert!(
        matches!(&events[0], Event::Item {status:Status::Failed,content:Content::Tool(t),parts:Some(p),..}
        if t.note=="exit 123456789" && p[1].text=="error")
    );
}

#[test]
fn read_ranges_and_edit_bodies_are_built_from_only_the_relevant_fields() {
    let (row, parts) = tool(
        "Read",
        json!({"file_path":"/home/dev/demo/sub/a"}),
        Value::Null,
        json!({"type":"text","file":{"startLine":7,"totalLines":42,"content":"a\nb\n","truncatedByTokenCap":true}}),
    );
    assert_eq!(row.detail, "sub");
    assert_eq!(row.note, "lines 7-8 of 42, cut at the token limit");
    assert_eq!(parts[0].format, Format::Source { from: 7 });
    let (row, parts) = tool(
        "Write",
        json!({"file_path":"/home/dev/elsewhere/sub/a"}),
        json!("ignored"),
        json!({"type":"update","originalFile":"ignored","content":"a\nb\n","structuredPatch":[]}),
    );
    assert_eq!(row.detail, "~/elsewhere/sub");
    assert_eq!(row.label, "Rewrite a");
    assert_eq!(row.changed, None);
    assert_eq!(parts[0].text, "a\nb\n");
    let (row, parts) = tool(
        "NotebookEdit",
        json!({"notebook_path":"/a/n.ipynb","edit_mode":"insert","new_source":"x"}),
        json!("ignored"),
        json!({"original_file":"ignored","updated_file":"ignored","new_source":"y"}),
    );
    assert_eq!(row.label, "Edit n.ipynb");
    assert_eq!(row.note, "insert");
    assert_eq!(parts[0].text, "y");
    let (row, parts) = tool(
        "Edit",
        json!({"file_path":"a"}),
        Value::Null,
        json!({"structuredPatch":[
            {"oldStart":1,"oldLines":1,"newStart":1,"newLines":0,"lines":["-gone"]},
            {"oldStart":9,"oldLines":0,"newStart":8,"newLines":2,"lines":["+x","+y"]}
        ]}),
    );
    assert_eq!(
        row.changed,
        Some(Changed {
            added: 2,
            removed: 1
        })
    );
    assert_eq!(
        parts[0].text,
        "@@ -1,1 +1,0 @@\n-gone\n@@ -9,0 +8,2 @@\n+x\n+y\n"
    );
}

#[test]
fn search_fetch_and_other_tools() {
    for (name, input, label, detail) in [
        (
            "Grep",
            json!({"pattern":"let","glob":"*.rs"}),
            "Search",
            "let in *.rs",
        ),
        (
            "Glob",
            json!({"pattern":"*","path":"/home/dev/demo/src"}),
            "Find files",
            "* in src",
        ),
        ("WebSearch", json!({"query":"q"}), "Search the web", "q"),
        ("Skill", json!({"skill":"docs"}), "Skill", "docs"),
        ("SendMessage", json!({"to":"A"}), "Message", "A"),
        (
            "TaskOutput",
            json!({"task_id":"a"}),
            "Read background output",
            "a",
        ),
        (
            "Monitor",
            json!({"description":"watch"}),
            "Monitor",
            "watch",
        ),
        (
            "Workflow",
            json!({"name":"test"}),
            "Agent: test",
            "workflow",
        ),
        ("Workflow", json!({"script":"go()"}), "Workflow", "workflow"),
        (
            "Unknown",
            json!({"name":"B","description":"A"}),
            "Unknown",
            "A",
        ),
    ] {
        let (row, parts) = tool(name, input, json!("report"), Value::Null);
        assert_eq!(row.label, label);
        assert_eq!(row.detail, detail);
        assert_eq!(parts.last().unwrap().text, "report");
    }
    let (row, parts) = tool(
        "WebFetch",
        json!({"url":"https://example.org:8000/path","prompt":"prompt"}),
        Value::Null,
        json!({"bytes":86016,"code":200,"result":"**hi**"}),
    );
    assert_eq!(row.label, "Fetch example.org");
    assert_eq!(row.note, "200, 84 KB");
    assert_eq!(parts[0].text, "prompt");
    assert_eq!(parts[1].format, Format::Markdown);
    let (row, _) = tool(
        "TaskStop",
        json!({"task_id":"id"}),
        json!("ok"),
        json!({"command":"sleep 10"}),
    );
    assert_eq!(row.detail, "sleep 10");
    let (row, parts) = tool(
        "mcp__example__look_up",
        json!({"a":5,"originalFile":"ignored","query":"target",
        "nested":[{"type":"base64","data":"ignored","original_file":"ignored","updated_file":"ignored"}]}),
        json!([{"type":"image","source":{"data":"ignored"}},{"type":"text","text":"hello"}]),
        Value::Null,
    );
    assert_eq!(row.label, "example: look_up");
    assert_eq!(row.detail, "target");
    assert!(!parts[0].text.contains("ignored"));
    assert!(parts[1].picture.is_some());
    assert_eq!(parts[2].text, "hello");
}

#[test]
fn multiple_results_and_malformed_structured_data_use_the_block_text() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    for id in ["a", "b"] {
        feed(w, call("Bash", id, json!({"command":id})));
    }
    let events = feed(
        w,
        json!({"type":"user","message":{"content":[
        {"type":"tool_result","tool_use_id":"b","content":"B"},
        {"type":"tool_result","tool_use_id":"a","content":"A"}
    ]},"tool_use_result":{"stdout":"ignored"}}),
    );
    for (event, key, output) in [(&events[0], Key(2), "B"), (&events[1], Key(1), "A")] {
        assert!(
            matches!(event,Event::Item{key:k,parts:Some(p),..} if *k==key && p[1].text==output)
        );
    }
    let (_, parts) = tool(
        "Read",
        json!({"file_path":"a"}),
        json!("fallback"),
        json!({"type":"text","file":{"content":false,"startLine":u64::MAX}}),
    );
    assert_eq!(parts[0].text, "fallback");
}

#[test]
fn a_background_task_can_disappear_before_its_notification() {
    for name in ["Bash", "Agent", "Monitor", "Workflow", "mcp__server__run"] {
        let mut wire = common::wire();
        let w = wire.as_mut();
        feed(
            w,
            call(name, "t", json!({"prompt":"do this","command":"go"})),
        );
        let list = json!({"type":"system","subtype":"background_tasks_changed","tasks":[
            {"task_id":"job","description":"work"},{"task_id":"other","description":"ambient","ambient":true}]});
        assert_eq!(
            feed(w, list.clone()),
            [Event::Background(vec!["work".into()])]
        );
        assert!(feed(w, list).is_empty());
        let start = feed(
            w,
            json!({"type":"system","subtype":"task_started","task_id":"job","tool_use_id":"t","workflow_name":"pipeline"}),
        );
        if name == "Workflow" {
            assert!(
                matches!(&start[0],Event::Item{content:Content::Tool(t),..} if t.label=="Agent: pipeline")
            );
        }
        let agent = matches!(name, "Agent" | "Workflow");
        let events = feed(w, result(json!(""), Value::Null));
        // An agent is only known to run on when Claude goes on without its report.
        let (events, note) = match agent {
            true => (events, ""),
            false => (start, "background"),
        };
        assert!(
            matches!(&events[0], Event::Item { status: Status::Running, content: Content::Tool(t), parts, .. }
                if t.note == note && parts.is_none() == agent)
        );
        let left = match name {
            "Bash" => vec![Sort::Command],
            "Monitor" => vec![Sort::Monitor],
            "mcp__server__run" => vec![Sort::Other("MCP call".into())],
            _ => vec![],
        };
        let left = left.into_iter();
        let left = left.map(|sort| Event::LeftRunning { key: Key(1), sort });
        assert_eq!(events[1..], left.collect::<Vec<_>>());
        assert!(feed(w,json!({"type":"system","subtype":"task_updated","task_id":"job","patch":{"status":"completed"}})).is_empty());
        let events = feed(
            w,
            json!({"type":"system","subtype":"background_tasks_changed","tasks":[]}),
        );
        assert!(
            matches!(events.as_slice(),[Event::Item{key:Key(1),status:Status::Stopped,..},Event::Background(tasks)] if tasks.is_empty())
        );
        let events = feed(
            w,
            json!({"type":"system","subtype":"task_notification","task_id":"job","status":"failed","summary":"failed (exit code 2)"}),
        );
        assert!(
            matches!(&events[0],Event::Item{key:Key(1),status:Status::Failed,content:Content::Tool(t),..} if t.note=="exit 2")
        );
    }
}

fn system(subtype: &str, more: Value) -> Value {
    let mut frame = json!({"type":"system","subtype":subtype});
    let fields = frame.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    frame
}

fn done(id: &str, data: Value) -> Value {
    let mut frame = result(json!("ok"), data);
    frame["message"]["content"][0]["tool_use_id"] = json!(id);
    frame
}

/// Its key, status, note and parts.
fn row(event: &Event) -> (u64, Status, &str, Option<Vec<&str>>) {
    let Event::Item {
        key,
        status,
        content: Content::Tool(tool),
        parts,
        ..
    } = event
    else {
        panic!("{event:?}")
    };
    let parts = parts.as_ref();
    let parts = parts.map(|parts| parts.iter().map(|p| p.text.as_str()).collect());
    (key.0, *status, &tool.note, parts)
}

#[test]
fn a_subagent_says_which_model_it_runs_on() {
    let details = |events: &[Event]| -> Vec<String> {
        let details = events.iter().filter_map(|event| match event {
            Event::Item {
                key: Key(1),
                content: Content::Tool(tool),
                ..
            } => Some(tool.detail.clone()),
            _ => None,
        });
        details.collect()
    };
    let says = |model: &str| json!({"type":"assistant","parent_tool_use_id":"t","message":{"model":model,"content":[{"type":"text","text":"hm"}]}});
    for (sort, model, detail) in [
        ("Explore", "claude-haiku-5-5", "Explore · Haiku 5.5"),
        ("", "claude-opus-5-6[1m]", "Opus 5.6"),
        ("", "claude-haiku-4-5-20251001", "Haiku 4.5"),
        ("", "claude-3-5-sonnet-20241022", "Sonnet 3.5"),
        ("", "claude-é-5", "é 5"),
        ("", "somebody/else", "somebody/else"),
        ("Explore", "claude-", "Explore"),
        ("Explore", "", "Explore"),
    ] {
        let mut wire = common::wire();
        let w = wire.as_mut();
        let input = json!({"prompt":"look","subagent_type":sort});
        assert_eq!(details(&feed(w, call("Agent", "t", input))), [sort]);
        let news = details(&feed(w, says(model)));
        assert_eq!(
            news,
            vec![detail; usize::from(!model.is_empty())],
            "{model}"
        );
        assert!(details(&feed(w, says(model))).is_empty(), "{model}");
        let report = json!({"status":"completed","content":[{"type":"text","text":"one"}]});
        assert_eq!(details(&feed(w, done("t", report))), [detail], "{model}");
        // Nothing that comes late has it run again.
        assert!(details(&feed(w, says("claude-opus-5-6"))).is_empty());
    }
}

#[test]
fn a_message_wakes_a_subagent_that_had_come_back() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let tasks = |tasks: Value| system("background_tasks_changed", json!({"tasks":tasks}));
    let running = json!([{"task_id":"job","description":"work"}]);
    feed(w, call("Agent", "first", json!({"prompt":"look"})));
    let start = |id: &str| system("task_started", json!({"task_id":"job","tool_use_id":id}));
    feed(w, start("first"));
    let report = json!({"status":"completed","content":[{"type":"text","text":"one"}]});
    feed(w, done("first", report));

    let input = json!({"to":"job","summary":"Go on","message":"and the rest"});
    feed(w, call("SendMessage", "more", input));
    feed(w, tasks(running));
    let events = feed(w, start("more"));
    assert_eq!(
        events.iter().map(row).collect::<Vec<_>>(),
        [(1, Status::Running, "", None)]
    );
    let events = feed(w, done("more", json!({"success":true,"pin":{"id":"job"}})));
    assert_eq!(row(&events[0]).1, Status::Running);
    assert_eq!(
        events[1],
        Event::Item {
            key: Key(3),
            parent: Some(Key(1)),
            status: Status::Done,
            content: Content::User("and the rest".into()),
            parts: None,
        }
    );
    let mut said = call("Bash", "step", json!({"command":"go"}));
    said["parent_tool_use_id"] = json!("first");
    let events = feed(w, said);
    assert!(matches!(
        events[0],
        Event::Item {
            parent: Some(Key(1)),
            ..
        }
    ));

    let events = feed(
        w,
        system(
            "task_notification",
            json!({"task_id":"job","tool_use_id":"more","status":"completed","summary":"two",
                "summary_is_report":true}),
        ),
    );
    let rows: Vec<_> = events.iter().map(row).collect();
    // The newest report is with the subagent, and it is the answer to the message.
    let newest = Some(vec!["look", "two"]);
    assert_eq!(rows[0], (1, Status::Done, "", newest));
    let (key, status, note, parts) = &rows[1];
    assert_eq!((*key, *status, *note), (2, Status::Done, ""));
    assert_eq!(parts.as_ref().unwrap().last(), Some(&"two"));
    assert_eq!(rows[2], (4, Status::Stopped, "", None));
    assert_eq!(rows.len(), 3);
}

#[test]
fn a_task_that_disappeared_makes_no_progress() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    feed(w, call("Workflow", "t", json!({"script":"go()"})));
    let tasks = json!({"tasks":[{"task_id":"job","description":"work"}]});
    feed(w, system("background_tasks_changed", tasks));
    feed(
        w,
        system("task_started", json!({"task_id":"job","tool_use_id":"t"})),
    );
    feed(w, done("t", json!({"status":"async_launched"})));
    let progress = |state: &str| {
        let agents = json!([{"type":"workflow_agent","index":1,"label":"one","state":state}]);
        let frame = json!({"task_id":"job","tool_use_id":"t","workflow_progress":agents});
        system("task_progress", frame)
    };
    assert_eq!(feed(w, progress("start")).len(), 2);
    let gone = feed(w, system("background_tasks_changed", json!({"tasks":[]})));
    assert_eq!(row(&gone[0]).1, Status::Stopped);
    assert_eq!(feed(w, progress("progress")), []);
}

#[test]
fn a_message_that_reaches_no_subagent_is_only_a_call() {
    for data in [
        json!({"success":false,"pin":{"id":"job"}}),
        json!({"success":true,"pin":{"id":"somebody else"}}),
        json!({"success":true}),
        json!("sent"),
    ] {
        let mut wire = common::wire();
        let w = wire.as_mut();
        feed(w, call("Agent", "first", json!({"prompt":"look"})));
        let start = json!({"task_id":"job","tool_use_id":"first"});
        feed(w, system("task_started", start));
        feed(w, call("SendMessage", "more", json!({"message":"hello"})));
        assert_eq!(feed(w, done("more", data)).len(), 1);
    }
}

#[test]
fn a_workflow_sends_only_the_agents_that_changed() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    feed(w, call("Workflow", "t", json!({"script":"go()"})));
    let tasks = json!({"tasks":[{"task_id":"job","description":"work"}]});
    feed(w, system("background_tasks_changed", tasks));
    let start = json!({"task_id":"job","tool_use_id":"t","workflow_name":"sweep"});
    feed(w, system("task_started", start));
    feed(w, done("t", json!({"status":"async_launched"})));
    let progress = |w: &mut dyn Protocol, agents: &[Value]| {
        let frame = json!({"task_id":"job","tool_use_id":"t","workflow_progress":agents});
        feed(w, system("task_progress", frame))
    };
    let agent = |n: usize, state: &str| {
        json!({"type":"workflow_agent","index":n,"label":format!("item {n}"),"phaseTitle":"Sweep",
            "agentId":"id","state":state,"promptPreview":"look"})
    };
    let mut agents: Vec<_> = (1..=1000).map(|n| agent(n, "start")).collect();
    agents[999]["agentId"] = Value::Null;
    let events = progress(w, &agents);
    // One of them has to wait, and says so.
    assert_eq!(events.len(), 1001);
    assert!(
        matches!(&events[1000], Event::Progress { key: Key(1001), calls: 0, line } if line == "Waiting to start")
    );
    assert!(progress(w, &agents).is_empty());

    agents[7]["state"] = json!("done");
    agents[7]["toolCalls"] = json!(3);
    agents[7]["resultPreview"] = json!("fine");
    agents[7]["lastToolName"] = json!("Bash");
    agents[7]["lastToolSummary"] = json!("ls");
    agents[8]["state"] = json!("error");
    agents[8]["error"] = json!("no");
    agents.push(json!({"type":"workflow_agent"}));
    agents.push(json!({"type":"workflow_phase","index":1,"title":"Sweep"}));
    let events = progress(w, &agents);
    assert_eq!(
        row(&events[0]),
        (9, Status::Done, "", Some(vec!["look", "fine"]))
    );
    assert!(
        matches!(&events[1], Event::Progress { key: Key(9), calls: 3, line } if line == "Bash: ls")
    );
    assert_eq!(
        row(&events[2]),
        (10, Status::Failed, "failed", Some(vec!["look", "no"]))
    );
    assert_eq!(events.len(), 3);

    let counts = json!({"task_id":"job","tool_use_id":"t","workflow_agent_tool_calls":[
        {"index":1,"toolCalls":u64::MAX},{"index":2,"toolCalls":0},{"index":5000,"toolCalls":1},{}]});
    let events = feed(w, system("task_progress", counts));
    assert!(matches!(
        &events[..],
        [Event::Progress {
            key: Key(2),
            calls: u32::MAX,
            ..
        }]
    ));

    let end =
        json!({"task_id":"job","tool_use_id":"t","status":"completed","summary":"It is done"});
    let events = feed(w, system("task_notification", end));
    assert_eq!(events.len(), 999);
    assert!(events[..998].iter().all(|e| row(e).1 == Status::Stopped));
    assert_eq!(row(&events[998]), (1, Status::Done, "", None));
}

#[test]
fn no_agent_of_a_workflow_outlives_a_failed_call() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    feed(w, call("Workflow", "t", json!({"script":"go()"})));
    let start = json!({"task_id":"job","tool_use_id":"t"});
    feed(w, system("task_started", start));
    let agent =
        json!({"type":"workflow_agent","index":1,"label":"one","agentId":"id","state":"progress"});
    let frame = json!({"task_id":"job","tool_use_id":"t","workflow_progress":[agent]});
    feed(w, system("task_progress", frame));
    let result = json!({"type":"tool_result","tool_use_id":"t","is_error":true,"content":"no"});
    let events = feed(w, json!({"type":"user","message":{"content":[result]}}));
    assert_eq!(row(&events[0]).1, Status::Stopped);
    assert_eq!(row(&events[1]).1, Status::Failed);
}

#[test]
fn multiple_choices_use_the_longest_complete_label() {
    let input = json!({"questions":[{"question":"Colors?","multiSelect":true,"options":[
        {"label":"Red"},{"label":"Red, blue"},{"label":"blue"},{"label":"Green"}
    ]}]});
    for (answer, expected) in [
        (
            "Red, blue, Green",
            "- [ ] Red\n- [x] Red, blue\n- [ ] blue\n- [x] Green\n",
        ),
        (
            "Red, blue, Greener",
            "- [ ] Red\n- [x] Red, blue\n- [ ] blue\n- [ ] Green\n\nRed, blue, Greener\n",
        ),
    ] {
        let mut data = input.clone();
        data["answers"] = json!({"Colors?":answer});
        let (_, parts) = tool("AskUserQuestion", input.clone(), Value::Null, data);
        assert_eq!(parts[0].text, format!("Colors?\n\n{expected}"));
    }
}

#[test]
fn the_question_body_keeps_own_words_and_checked_labels() {
    let input = json!({"questions":[
        {"header":"Choice","question":"Which?","multiSelect":true,"options":[{"label":"A"},{"label":"B"}]},
        {"header":"Reason","question":"Why?","options":[{"label":"Always"}]}
    ]});
    let mut data = input.clone();
    data["answers"] = json!({"Which?":"A, B","Why?":"My own words,\nin full."});
    let (row, parts) = tool("AskUserQuestion", input, Value::Null, data);
    assert_eq!(row.detail, "A, B; My own words,");
    assert_eq!(parts[0].format, Format::Markdown);
    assert_eq!(
        parts[0].text,
        "Which?\n\n- [x] A\n- [x] B\n\nWhy?\n\n- [ ] Always\n\nMy own words,\nin full.\n"
    );
}

fn started(task: &str, id: &str, kind: &str) -> Value {
    let words = "the words";
    system(
        "task_started",
        json!({"task_id":task,"tool_use_id":id,"task_type":kind,"description":words,"session_id":"5dbb"}),
    )
}

fn list(task: &str, kind: &str) -> Value {
    let task = json!({"task_id":task,"task_type":kind,"description":"the words"});
    system("background_tasks_changed", json!({"tasks":[task]}))
}

fn begin(w: &mut dyn Protocol) {
    let init = json!({"session_id":"5dbb","cwd":"/home/me/a.b"});
    feed(w, system("init", init));
}

fn file(event: &Event) -> Option<&str> {
    let Event::Item { parts, .. } = event else {
        panic!("{event:?}")
    };
    parts.as_ref()?.last()?.file.as_deref()
}

#[test]
fn work_of_any_sort_is_named_and_none_is_dropped() {
    for (name, kind, sort) in [
        ("Bash", "local_bash", Sort::Command),
        ("Monitor", "local_bash", Sort::Monitor),
        ("Monitor", "monitor_ws", Sort::Monitor),
        ("Bash", "dream", Sort::Other("dream".into())),
        ("mcp__a__b", "mcp_task", Sort::Other("mcp_task".into())),
    ] {
        let mut wire = common::wire();
        let w = wire.as_mut();
        begin(w);
        feed(w, call(name, "t", json!({"command":"go"})));
        feed(w, list("b1", kind));
        let events = feed(w, started("b1", "t", kind));
        assert_eq!(events[1..], [Event::LeftRunning { key: Key(1), sort }]);
        assert_eq!(row(&events[0]).2, "background");
        let is_known = kind == "local_bash";
        let file = file(&events[0]);
        assert_eq!(
            file.is_some_and(|f| f.ends_with("/-home-me-a-b/5dbb/tasks/b1.output")),
            is_known
        );
    }
}

#[test]
fn work_that_no_call_started_has_a_row_too() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    begin(w);
    let quiet = |field: &str| {
        let mut frame = started("b0", "none", "dream");
        frame[field] = json!(true);
        frame
    };
    feed(w, list("b0", "dream"));
    assert_eq!(feed(w, quiet("ambient")), []);
    assert_eq!(feed(w, quiet("skip_transcript")), []);
    feed(w, list("b1", "dream"));
    let events = feed(w, started("b1", "none", "dream"));
    let Event::Item {
        content: Content::Tool(tool),
        parent: None,
        ..
    } = &events[0]
    else {
        panic!("{events:?}")
    };
    assert_eq!((&*tool.name, &*tool.label), ("dream", "the words"));
    assert!(
        matches!(&events[1], Event::LeftRunning { sort: Sort::Other(name), .. } if name == "dream")
    );
    let end =
        json!({"task_id":"b1","status":"completed","output_file":"/tmp/x.output","summary":"over"});
    let events = feed(w, system("task_notification", end));
    assert_eq!(row(&events[0]).1, Status::Done);
    assert_eq!(file(&events[0]), Some("/tmp/x.output"));
}

/// Claude lists it first as a rule, but nothing says so.
#[test]
fn work_that_no_call_started_has_a_row_in_either_order() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    begin(w);
    for task in ["b1", "b2", "b3"] {
        assert_eq!(feed(w, started(task, task, "dream")), []);
    }
    let end = json!({"task_id":"b2","status":"completed"});
    feed(w, system("task_notification", end));
    // A reload comes between the two.
    let mut wire = Claude.restore(w.save().unwrap()).unwrap();
    let w = wire.as_mut();
    let tasks = ["b1", "b2", "b3"]
        .map(|id| json!({"task_id":id,"task_type":"dream","description":"the words"}));
    let all = system("background_tasks_changed", json!({"tasks":tasks}));
    let rows = |events: Vec<Event>| {
        let is_left = |e: &&Event| matches!(e, Event::LeftRunning { .. });
        events.iter().filter(is_left).count()
    };
    assert_eq!(rows(feed(w, all.clone())), 2, "one was over before");
    assert_eq!(rows(feed(w, all)), 0);
}

#[test]
fn a_command_that_the_agent_waits_for_names_its_file_and_then_its_output() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    begin(w);
    feed(w, call("Bash", "t", json!({"command":"go"})));
    let events = feed(w, started("b1", "t", "local_bash"));
    assert_eq!(events.len(), 1, "it is not left running");
    assert_eq!(
        row(&events[0]),
        (1, Status::Running, "", Some(vec!["go", ""]))
    );
    assert!(file(&events[0]).unwrap().ends_with("/5dbb/tasks/b1.output"));
    let events = feed(w, result(json!("ok"), json!({"stdout":"ok","stderr":""})));
    assert_eq!(
        row(&events[0]),
        (1, Status::Done, "", Some(vec!["go", "ok"]))
    );
    assert_eq!(file(&events[0]), None);
}

#[test]
fn a_command_that_is_stopped_gives_no_output_and_no_file() {
    let mut by_result = result(json!("The user doesn't want"), json!("User rejected"));
    by_result["message"]["content"][0]["is_error"] = true.into();
    by_result["tool_result_meta"] = json!([{"id":"t","call_ended":"stopped_during_run"}]);
    let by_turn = json!({"type":"result","subtype":"error_during_execution","is_error":true});
    for end in [by_result, by_turn] {
        let mut wire = common::wire();
        let w = wire.as_mut();
        begin(w);
        feed(w, call("Bash", "t", json!({"command":"go"})));
        assert!(file(&feed(w, started("b1", "t", "local_bash"))[0]).is_some());
        let events = feed(w, end);
        let stopped = (1, Status::Stopped, "", Some(vec!["go", ""]));
        assert_eq!(row(&events[0]), stopped);
        assert_eq!(file(&events[0]), None);
    }
    // Claude leaves this file where it is.
    let mut wire = common::wire();
    let w = wire.as_mut();
    begin(w);
    feed(w, call("Bash", "t", json!({"command":"go"})));
    feed(w, started("b1", "t", "local_bash"));
    feed(w, list("b1", "local_bash"));
    let none = system("background_tasks_changed", json!({"tasks":[]}));
    let events = feed(w, none);
    assert_eq!(row(&events[0]), (1, Status::Stopped, "", None));
}

#[test]
fn a_command_can_run_on_after_the_agent_waited_for_it() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    begin(w);
    feed(w, call("Bash", "t", json!({"command":"go"})));
    feed(w, started("b1", "t", "local_bash"));
    let events = feed(w, list("b1", "local_bash"));
    assert_eq!(events[0], Event::Background(vec!["the words".into()]));
    assert_eq!(row(&events[1]).2, "background");
    assert!(matches!(
        events[2],
        Event::LeftRunning {
            sort: Sort::Command,
            ..
        }
    ));
    // Claude's own word for the file counts.
    let moved = json!({"stdout":"ok so far","backgroundOutputPath":"/elsewhere/b1.output"});
    let events = feed(w, result(json!("ok"), moved.clone()));
    assert_eq!(file(&events[0]), Some("/elsewhere/b1.output"));
    assert_eq!(feed(w, result(json!("ok"), moved)), []);
}

#[test]
fn only_a_failure_has_an_exit_code() {
    for (status, summary, note) in [
        (
            "failed",
            "Background command \"Bad\" failed with exit code 3",
            "exit 3",
        ),
        (
            "failed",
            "Monitor \"Watch\" script failed (exit 6)",
            "exit 6",
        ),
        ("failed", "Monitor \"exit 5\" failed", "failed"),
        ("failed", "it broke", "failed"),
        (
            "completed",
            "Background command \"Fine\" completed (exit code 0)",
            "",
        ),
        ("stopped", "Check exit 7", ""),
    ] {
        let mut wire = common::wire();
        let w = wire.as_mut();
        feed(w, call("Bash", "t", json!({"command":"go"})));
        feed(w, list("b1", "local_bash"));
        feed(w, started("b1", "t", "local_bash"));
        let end = json!({"task_id":"b1","status":status,"summary":summary});
        let events = feed(w, system("task_notification", end));
        assert_eq!(row(&events[0]).2, note, "{summary}");
    }
}

/// Claude is in `now`, and began in `folder`.
fn init(session: &str, now: &str, folder: &str) -> Value {
    let folders = json!({"session_id":session,"cwd":now,"original_cwd":folder});
    system("init", folders)
}

#[test]
fn the_file_is_where_claude_first_needed_one() {
    let first = || init("s1", "/w", "/w");
    let below = || init("s1", "/w/sub", "/w");
    let cleared = || init("s2", "/w", "/w");
    let inside = || init("s1", "/w/tree", "/w/tree");
    let hook = || {
        system(
            "hook_started",
            json!({"session_id":"s1","hook_event":"SessionStart"}),
        )
    };
    let search = || call("ToolSearch", "s", json!({"query":"select:EnterWorktree"}));
    let enter = || call("EnterWorktree", "t", json!({"name":"tree"}));
    let entered = || result(json!("ok"), json!({"worktreePath":"/w/tree"}));
    for (name, before, place) in [
        ("nothing yet", vec![first()], "-w/s1"),
        ("cd", vec![first(), run("one"), below()], "-w/s1"),
        ("cd at once", vec![below()], "-w/s1"),
        ("clear", vec![first(), run("one"), cleared()], "-w/s1"),
        ("clear before", vec![first(), search(), cleared()], "-w/s2"),
        (
            "hook, clear",
            vec![hook(), first(), cleared()],
            "-home-dev-demo/s1",
        ),
        ("hook, tree", vec![hook(), inside()], "-home-dev-demo/s1"),
        (
            "read",
            vec![
                first(),
                call("Read", "r", json!({"file_path":"/w/a"})),
                cleared(),
            ],
            "-w/s1",
        ),
        (
            "edit",
            vec![
                first(),
                call("Edit", "e", json!({"file_path":"/w/a"})),
                cleared(),
            ],
            "-w/s1",
        ),
        (
            "a program without a call",
            vec![first(), started("b0", "none", "local_bash"), cleared()],
            "-w/s1",
        ),
        (
            "tree",
            vec![first(), search(), enter(), entered()],
            "-w-tree/s1",
        ),
        (
            "tree, then a turn",
            vec![first(), enter(), entered(), run("one"), inside()],
            "-w-tree/s1",
        ),
        (
            "tree too late",
            vec![first(), run("one"), enter(), entered(), inside()],
            "-w/s1",
        ),
    ] {
        let mut wire = common::wire();
        let w = wire.as_mut();
        for frame in before {
            feed(w, frame);
        }
        feed(w, run("two"));
        let mut start = started("b1", "two", "local_bash");
        start["session_id"] = "s2".into();
        let events = feed(w, start);
        let end = format!("/{place}/tasks/b1.output");
        let file = file(&events[0]).unwrap();
        assert!(file.ends_with(&end), "{name}: {file}");
    }
}

fn run(id: &str) -> Value {
    call("Bash", id, json!({"command":"go"}))
}

/// What the build before `Event::LeftRunning` handed over while a command ran on.
const OLDER: &str = include_str!("saved/background_command.json");

#[test]
fn a_session_of_an_older_build_goes_on() {
    let file = "/tmp/claude-1000/-home-dev-demo/5dbb8de9-0c48-4e54-9c9c-2a14de1e6730/tasks/bbi6vxoln.output";
    let end = json!({"task_id":"bbi6vxoln","status":"completed","output_file":file});
    let end = system("task_notification", end);
    for lists in [false, true] {
        let mut wire = Claude.restore(serde_json::from_str(OLDER).unwrap());
        let w = wire.as_mut().unwrap().as_mut();
        if lists {
            let events = feed(w, list("bbi6vxoln", "local_bash"));
            let sort = Sort::Command;
            let left = Event::LeftRunning { key: Key(1), sort };
            assert_eq!(events.last(), Some(&left));
            assert_eq!(feed(w, list("bbi6vxoln", "local_bash")), []);
        }
        let events = feed(w, end.clone());
        let parts = vec!["sleep 1; echo finished", ""];
        assert_eq!(row(&events[0]), (1, Status::Done, "", Some(parts)));
        assert_eq!(self::file(&events[0]), Some(file));
    }
}

#[test]
fn a_session_of_an_older_build_finds_its_files_again_with_the_next_turn() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    feed(w, init("s1", "/w", "/w"));
    feed(w, run("one"));
    let mut older = w.save().unwrap();
    let files = older["calls"]["files"].as_object_mut().unwrap();
    files["project"] = "-w-sub".into();
    files.remove("session").unwrap();
    files.remove("used").unwrap();
    let mut wire = Claude.restore(older).unwrap();
    let w = wire.as_mut();
    let named = |w: &mut dyn Protocol, id: &str, end: &str| {
        feed(w, run(id));
        let mut start = started(id, id, "local_bash");
        start["session_id"] = "s1".into();
        let events = feed(w, start);
        let file = file(&events[0]).unwrap();
        assert!(file.ends_with(end), "{file}");
    };
    named(w, "two", "/-w-sub/s1/tasks/two.output");
    feed(w, init("s1", "/w/sub", "/w"));
    named(w, "three", "/-w/s1/tasks/three.output");
}
