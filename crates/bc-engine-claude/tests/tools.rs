#![cfg(test)]

mod common;
#[path = "tools/pictures.rs"]
mod pictures;

use bc_engine::{Cx, Event, Key, NewPart, Protocol};
use bc_proto::{Changed, Content, Format, Status, Tool};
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
        let events = feed(w, result(json!(""), Value::Null));
        let agent = matches!(name, "Agent" | "Workflow");
        let note = if agent { "" } else { "background" };
        assert!(
            matches!(&events[0], Event::Item { status: Status::Running, content: Content::Tool(t), parts, .. }
                if t.note == note && parts.is_none() == agent)
        );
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
