use crate::{list, string};
use bc_proto::{Choice, Question};
use serde_json::Value;
use std::fmt::Write;

pub(crate) fn parse(input: &Value) -> Vec<Question> {
    list(&input["questions"])
        .iter()
        .map(|q| Question {
            header: string(q, "header").into(),
            text: string(q, "question").into(),
            multi: q["multiSelect"] == true,
            choices_only: false,
            choices: list(&q["options"])
                .iter()
                .map(|c| Choice {
                    label: string(c, "label").into(),
                    text: string(c, "description").into(),
                    preview: c["preview"].as_str().map(str::to_owned),
                })
                .collect(),
        })
        .collect()
}

pub(crate) fn label(input: &Value) -> String {
    let questions = list(&input["questions"]);
    let headers = questions
        .iter()
        .filter_map(|q| q["header"].as_str())
        .collect::<Vec<_>>()
        .join(", ");
    match questions.len() {
        0 => "Question".into(),
        1 if headers.is_empty() => "Question".into(),
        1 => format!("Question: {headers}"),
        n => format!("{n} questions: {headers}"),
    }
}

pub(crate) fn body(input: &Value, answers: &Value) -> (String, String) {
    let mut text = String::new();
    let mut detail = Vec::new();
    for q in parse(input) {
        if !text.is_empty() {
            text.push('\n');
        }
        let _ = writeln!(text, "{}\n", q.text);
        let answer = string(answers, &q.text);
        if !answer.is_empty() {
            detail.push(answer);
        }
        let mut selected = Vec::new();
        let mut rest = answer;
        while !rest.is_empty() {
            let matches = q.choices.iter().filter_map(|choice| {
                let tail = rest.strip_prefix(&choice.label)?;
                (tail.is_empty() || q.multi && tail.starts_with(", "))
                    .then_some((choice.label.as_str(), tail))
            });
            let Some((label, tail)) = matches.max_by_key(|(label, _)| label.len()) else {
                break;
            };
            selected.push(label);
            rest = tail.strip_prefix(", ").unwrap_or(tail);
        }
        for choice in &q.choices {
            let mark = if selected.contains(&choice.label.as_str()) {
                "x"
            } else {
                " "
            };
            let _ = write!(text, "- [{mark}] {}", choice.label);
            if !choice.text.is_empty() {
                let _ = write!(text, ": {}", choice.text);
            }
            text.push('\n');
        }
        if !rest.is_empty() {
            let _ = writeln!(text, "\n{answer}");
        }
    }
    (detail.join("; "), text)
}
