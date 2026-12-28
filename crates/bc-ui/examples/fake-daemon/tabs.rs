use crate::{error, not_found};
use bc_proto::{BrowserTab, CallError, ErrorCode, Reply, home, tab_mark, tab_title};
use std::collections::HashMap;
use std::time::Duration;

pub const ARCHIVE: &str = "4";

#[derive(Default)]
pub struct Tabs {
    list: Vec<BrowserTab>,
    pub delay: Duration,
    kept: HashMap<String, String>,
}

impl Tabs {
    pub fn new(number: usize, seconds: u64) -> Self {
        let list = (0..number).map(|i| {
            let (title,site) = match i {
                0 => ("Weekly report".into(),"news.example"),
                1 => ("Café repairs".into(),"www.news.example"),
                2 => (String::new(),"untitled.example"),
                3 => ("Blank page".into(),"empty.example"),
                4 => ("Archive of city notices".into(),"archive.example"),
                5 => ("A look at what the court decided about the disputed site of the new railway station".into(),"news.example"),
                6 => ("Team chat".into(),"chat.example"),
                _ => (format!("Post {i} about the railway station"),"posts.example"),
            };
            BrowserTab {id:i.to_string(),title,address:format!("https://{site}/read/{i}")}
        }).collect();
        Self {
            list,
            delay: Duration::from_secs(seconds),
            ..Default::default()
        }
    }

    pub fn reply(&self) -> Reply {
        Reply::Tabs {
            list: self.list.clone(),
            unsure: 0,
        }
    }

    pub fn keep(&mut self, id: &str) -> Result<Reply, CallError> {
        let tab = self
            .list
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| not_found("tab"))?;
        if id == "3" {
            return Err(error(ErrorCode::Internal, "The page has no text to read."));
        }
        let number = self.kept.len() as u64 + 1;
        let path = home::tab(&home::home().ok_or_else(|| not_found("home"))?, number);
        let title = tab_title(&tab.title, &tab.address);
        let text = format!(
            "# {title}\n\n{}\n\nThe council meets on Friday to vote on the railway station. The plans are on display at the town hall.",
            tab.address
        );
        self.kept.insert(path.to_string_lossy().into_owned(), text);
        Ok(Reply::Tab(tab_mark(
            number,
            &title,
            &tab.address,
            id == "6",
        )))
    }

    pub fn file(&self, path: &str) -> Option<Reply> {
        Some(Reply::File {
            path: path.into(),
            text: self.kept.get(path)?.clone(),
        })
    }
}

#[test]
fn sample_marks_open_in_the_reader() {
    let mut tabs = Tabs::new(5000, 2);
    assert_eq!(tabs.list.len(), 5000);
    assert!(tabs.keep("3").is_err());
    assert_eq!(
        tabs.keep("0").unwrap(),
        Reply::Tab("[Tab #1 Weekly report]".into())
    );
    let path = home::tab(&home::home().unwrap(), 1);
    assert!(
        matches!(tabs.file(&path.to_string_lossy()),Some(Reply::File {text,..}) if text.contains("Weekly report"))
    );
}
