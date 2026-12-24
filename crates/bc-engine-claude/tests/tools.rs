#![cfg(test)]

mod common;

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
        ("Workflow", json!({"name":"test"}), "Workflow", "test"),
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
    assert_eq!(parts[1].text, "hello");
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
                matches!(&start[0],Event::Item{content:Content::Tool(t),..} if t.detail=="pipeline")
            );
        }
        let events = feed(w, result(json!(""), Value::Null));
        let note = if name == "Agent" { "" } else { "background" };
        assert!(
            matches!(&events[0], Event::Item { status: Status::Running, content: Content::Tool(t), parts, .. }
                if t.note == note && parts.is_none() == (name == "Agent"))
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

#[test]
fn a_resumed_task_reports_progress_on_the_newest_call() {
    let mut wire = common::wire();
    let w = wire.as_mut();
    let start = |id: &str| json!({"type":"system","subtype":"task_started","task_id":"job","tool_use_id":id});
    feed(w, call("Agent", "t", json!({"prompt":"first"})));
    feed(w, start("t"));
    feed(
        w,
        json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"job","description":"work"}]}),
    );
    feed(w, result(json!(""), json!({"status":"async_launched"})));
    feed(
        w,
        json!({"type":"system","subtype":"background_tasks_changed","tasks":[]}),
    );

    feed(w, call("Agent", "resume", json!({"prompt":"more"})));
    feed(w, start("resume"));
    let events = feed(
        w,
        json!({"type":"system","subtype":"task_progress","task_id":"job","description":"working"}),
    );
    assert!(
        matches!(events.as_slice(), [Event::Item { key: Key(2), content: Content::Tool(t), .. }] if t.detail == "working")
    );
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
