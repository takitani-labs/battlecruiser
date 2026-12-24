use crate::{command::script, items::Items, list, nonempty, rpc, string, tools};
use bc_engine::{Cx, Event, Key, rows::*};
use bc_proto::{Answer, Ask, Choice, Content, Format, Question, Status, ToolKind};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Default)]
pub(crate) struct Asks(BTreeMap<String, Open>);

struct Open {
    thread: String,
    /// `None` for a question that the agent does not wait for. Its answer is a message.
    request: Option<Value>,
    what: What,
    row: Option<Row>,
}

enum What {
    Command,
    /// A server of the agent's that wants a yes or a no.
    Consent,
    Form(Vec<Field>),
    Questions(Vec<Value>),
}

struct Row {
    key: Key,
    parent: Option<Key>,
    questions: Vec<Question>,
}

impl Row {
    fn item(&self, status: Status, answers: &[Vec<String>], note: &str) -> Event {
        let headers: Vec<_> = self.questions.iter().map(|q| q.header.as_str()).collect();
        let headers = headers.join(", ");
        let label = match self.questions.len() {
            1 => with_detail("Question", &headers, ": "),
            n if headers.trim_matches([',', ' ']).is_empty() => format!("{n} questions"),
            n => format!("{n} questions: {headers}"),
        };
        let said: Vec<_> = answers.iter().map(|a| a.join(", ")).collect();
        let said: Vec<_> = said.into_iter().filter(|a| !a.is_empty()).collect();
        let mut tool = tools::tool(
            "request_user_input",
            ToolKind::Question,
            &label,
            &said.join("; "),
        );
        tool.note = note.into();
        let mut parts = vec![];
        add(&mut parts, Format::Markdown, self.body(answers));
        Event::Item {
            key: self.key,
            parent: self.parent,
            status,
            content: Content::Tool(tool),
            parts: Some(parts),
        }
    }

    fn body(&self, answers: &[Vec<String>]) -> String {
        let mut text = String::new();
        for (at, question) in self.questions.iter().enumerate() {
            let answer = answers.get(at).map_or(&[][..], Vec::as_slice);
            if at > 0 {
                text.push('\n');
            }
            let _ = writeln!(text, "{}\n", question.text);
            for choice in &question.choices {
                let mark = if answer.contains(&choice.label) {
                    "x"
                } else {
                    " "
                };
                let _ = writeln!(
                    text,
                    "- [{mark}] {}",
                    with_detail(&choice.label, &choice.text, ": ")
                );
            }
            let listed = |a: &&String| question.choices.iter().any(|c| c.label == **a);
            for own in answer.iter().filter(|a| !listed(a)) {
                let _ = writeln!(text, "\n{own}");
            }
        }
        text
    }
}

impl Asks {
    /// A request of the server's. Each one gets an answer, now or when the person gives it.
    pub fn request(
        &mut self,
        method: &str,
        id: &Value,
        params: &Value,
        items: &mut Items,
        cx: &mut Cx,
    ) {
        let thread = string(params, "threadId");
        let Some(parent) = items.place(thread) else {
            rpc::refuse(id, cx);
            return;
        };
        let reason = string(params, "reason");
        let (what, ask) = match method {
            "item/tool/requestUserInput" => {
                let questions = list(&params["questions"]);
                let ask = questions.iter().map(question).collect();
                (What::Questions(questions.to_vec()), Ask::Questions(ask))
            }
            "item/commandExecution/requestApproval" => (
                What::Command,
                Ask::Approval {
                    title: "Run a command".into(),
                    subject: script(string(params, "command")),
                    reason: reason.into(),
                },
            ),
            "item/fileChange/requestApproval" => {
                let id = string(params, "itemId");
                let mut rows = items.rows.values();
                let edit = rows.find(|row| row.thread == thread && row.id == id);
                let (title, subject) = match edit {
                    Some(row) => (row.tool.label.clone(), row.tool.detail.clone()),
                    None => ("Edit files".into(), String::new()),
                };
                let reason = reason.into();
                (
                    What::Command,
                    Ask::Approval {
                        title,
                        subject,
                        reason,
                    },
                )
            }
            "mcpServer/elicitation/request" => {
                // The account runs with full access, in which Codex asks before some of these calls all the same.
                if params["_meta"]["codex_approval_kind"] == "mcp_tool_call" {
                    rpc::answer(id, json!({"action":"accept","content":{}}), cx);
                    return;
                }
                let message = string(params, "message");
                match form(params) {
                    Some(fields) if fields.is_empty() => (
                        What::Consent,
                        Ask::Approval {
                            title: line(&format!("{} asks", string(params, "serverName"))),
                            subject: message.into(),
                            reason: String::new(),
                        },
                    ),
                    Some(fields) => {
                        let mut questions: Vec<_> =
                            fields.iter().map(|f| f.question.clone()).collect();
                        if let Some(first) = questions.first_mut() {
                            first.text = with_detail(message, &first.text, "\n\n");
                        }
                        (What::Form(fields), Ask::Questions(questions))
                    }
                    None => {
                        rpc::answer(id, json!({"action":"decline"}), cx);
                        return;
                    }
                }
            }
            _ => {
                rpc::refuse(id, cx);
                return;
            }
        };
        let row = match (&what, &ask) {
            (What::Questions(_), Ask::Questions(questions)) => Some(Row {
                key: items.key(),
                parent,
                questions: questions.clone(),
            }),
            _ => None,
        };
        // The numbers of the requests begin again with every process, and an old window can still answer an old one.
        let name = format!("{id} {}", string(params, "turnId"));
        if let Some(row) = &row {
            cx.events.push(row.item(Status::Running, &[], ""));
        }
        let open = Open {
            thread: thread.into(),
            request: Some(id.clone()),
            what,
            row,
        };
        self.0.insert(name.clone(), open);
        cx.events.push(Event::Asked {
            ask: name,
            what: ask,
        });
    }

    /// Questions that came as a message: the agent works on and reads the answer when there is one.
    pub fn later(&mut self, thread: &str, item: &Value, items: &mut Items, cx: &mut Cx) {
        let (Some(parent), Some(id)) = (items.place(thread), nonempty(&item["id"])) else {
            return;
        };
        if self.0.contains_key(id) {
            return;
        }
        let asked = list(&item["questions"]);
        let questions: Vec<_> = asked
            .iter()
            .map(|q| Question {
                header: String::new(),
                text: string(q, "title").into(),
                multi: false,
                choices: list(&q["options"])
                    .iter()
                    .filter_map(nonempty)
                    .map(choice)
                    .collect(),
            })
            .collect();
        let row = Row {
            key: items.key(),
            parent,
            questions: questions.clone(),
        };
        cx.events.push(row.item(Status::Done, &[], ""));
        let open = Open {
            thread: thread.into(),
            request: None,
            what: What::Questions(asked.to_vec()),
            row: Some(row),
        };
        self.0.insert(id.into(), open);
        cx.events.push(Event::Asked {
            ask: id.into(),
            what: Ask::Questions(questions),
        });
    }

    /// Gives back the thread and the message, for an answer that has to go in as one.
    pub fn answer(&mut self, ask: &str, answer: Answer, cx: &mut Cx) -> Option<(String, String)> {
        let Open {
            thread,
            request,
            what,
            row,
        } = self.0.remove(ask)?;
        let said = match answer {
            Answer::Choices(choices) => Some(choices),
            Answer::Allow => Some(vec![]),
            Answer::Deny => None,
        };
        let mut shown = said.clone().unwrap_or_default();
        if let What::Questions(questions) = &what {
            for (question, answer) in questions.iter().zip(&mut shown) {
                if question["isSecret"] == true && !answer.is_empty() {
                    *answer = vec!["Not shown".into()];
                }
            }
        }
        let mut message = None;
        let result = match (what, &said) {
            (What::Command, Some(_)) => json!({"decision":"accept"}),
            (What::Command, None) => json!({"decision":"decline"}),
            (What::Consent | What::Form(_), None) => json!({"action":"decline"}),
            (What::Consent, Some(_)) => json!({"action":"accept","content":{}}),
            (What::Form(fields), Some(choices)) => {
                let answered = fields.iter().zip(choices);
                let content: Map<_, _> = answered
                    .filter_map(|(field, chosen)| Some((field.name.clone(), field.value(chosen)?)))
                    .collect();
                json!({"action":"accept","content":content})
            }
            (What::Questions(questions), said) => {
                let answered = questions.iter().zip(said.iter().flatten());
                let answered = answered.filter(|(_, chosen)| !chosen.is_empty());
                if request.is_none() {
                    let texts: Vec<_> = answered
                        .map(|(q, chosen)| format!("{}\n{}", string(q, "title"), chosen.join(", ")))
                        .collect();
                    message = (!texts.is_empty()).then(|| (thread, texts.join("\n\n")));
                    Value::Null
                } else {
                    let answers: Map<_, _> = answered
                        .map(|(q, chosen)| (string(q, "id").into(), json!({"answers":chosen})))
                        .collect();
                    json!({"answers":answers})
                }
            }
        };
        if let Some(id) = request {
            rpc::answer(&id, result, cx);
        }
        if let Some(row) = row {
            let note = if said.is_none() { "declined" } else { "" };
            cx.events.push(row.item(Status::Done, &shown, note));
        }
        message
    }

    /// The server answered it itself, or no longer needs it.
    pub fn resolved(&mut self, id: &Value, cx: &mut Cx) {
        self.withdraw(|open| open.request.as_ref() == Some(id), cx);
    }

    /// With a turn goes what it waited for.
    pub fn end(&mut self, thread: &str, cx: &mut Cx) {
        self.withdraw(|open| open.request.is_some() && open.thread == thread, cx);
    }

    fn withdraw(&mut self, gone: impl Fn(&Open) -> bool, cx: &mut Cx) {
        for (name, open) in self.0.extract_if(.., |_, open| gone(open)) {
            cx.events.push(Event::AskWithdrawn(name));
            if let Some(row) = open.row {
                cx.events.push(row.item(Status::Stopped, &[], ""));
            }
        }
    }
}

fn choice(label: &str) -> Choice {
    Choice {
        label: label.into(),
        text: String::new(),
        preview: None,
    }
}

fn question(q: &Value) -> Question {
    Question {
        header: string(q, "header").into(),
        text: string(q, "question").into(),
        multi: false,
        choices: list(&q["options"])
            .iter()
            .map(|c| Choice {
                text: string(c, "description").into(),
                ..choice(string(c, "label"))
            })
            .collect(),
    }
}

/// One entry of the form that a server of the agent's wants filled in.
struct Field {
    name: String,
    kind: Kind,
    question: Question,
}

enum Kind {
    Text,
    Number,
    Bool,
    /// What each choice is called in the answer.
    One(Vec<Value>),
    Many(Vec<Value>),
}

/// `None` for what is more than a list of questions.
fn form(params: &Value) -> Option<Vec<Field>> {
    if params["mode"] != "form" {
        return None;
    }
    let fields = params["requestedSchema"]["properties"].as_object()?;
    fields
        .iter()
        .map(|(name, schema)| field(name, schema))
        .collect()
}

fn field(name: &str, schema: &Value) -> Option<Field> {
    let mut choices = vec![];
    let kind = match string(schema, "type") {
        "string" => match options(schema, "oneOf") {
            Some((values, names)) => {
                choices = names;
                Kind::One(values)
            }
            None => Kind::Text,
        },
        "array" => {
            let (values, names) = options(&schema["items"], "anyOf")?;
            choices = names;
            Kind::Many(values)
        }
        "number" | "integer" => Kind::Number,
        "boolean" => {
            choices = vec![choice("Yes"), choice("No")];
            Kind::Bool
        }
        _ => return None,
    };
    let title = nonempty(&schema["title"]).unwrap_or(name);
    let (header, text) = match nonempty(&schema["description"]) {
        Some(text) => (title, text),
        None => ("", title),
    };
    Some(Field {
        name: name.into(),
        question: Question {
            header: header.into(),
            text: text.into(),
            multi: matches!(kind, Kind::Many(_)),
            choices,
        },
        kind,
    })
}

/// The values to choose from and their names, in the two ways that a schema can give them.
fn options(schema: &Value, titled: &str) -> Option<(Vec<Value>, Vec<Choice>)> {
    if let Some(all) = schema[titled].as_array() {
        let named = |o: &Value| (o["const"].clone(), choice(string(o, "title")));
        return Some(all.iter().map(named).unzip());
    }
    let values = schema["enum"].as_array()?;
    let names = list(&schema["enumNames"]);
    let name = |(at, value): (usize, &Value)| {
        let name = names.get(at).and_then(nonempty);
        choice(name.or(value.as_str()).unwrap_or_default())
    };
    let names = values.iter().enumerate().map(name).collect();
    Some((values.clone(), names))
}

impl Field {
    fn value(&self, chosen: &[String]) -> Option<Value> {
        let first = chosen.first()?;
        let named = |values: &[Value], label: &String| {
            let at = self.question.choices.iter().position(|c| c.label == *label);
            let value = at.and_then(|at| values.get(at)).cloned();
            value.unwrap_or_else(|| label.as_str().into())
        };
        Some(match &self.kind {
            Kind::Text => chosen.join(", ").into(),
            Kind::Number => match first.trim().parse() {
                Ok(number) => Value::Number(number),
                Err(_) => first.as_str().into(),
            },
            Kind::Bool => (first == "Yes").into(),
            Kind::One(values) => named(values, first),
            Kind::Many(values) => chosen.iter().map(|label| named(values, label)).collect(),
        })
    }
}
