//! The page, as it lies in `page/`. There is no build step: a phone gets these files.

pub struct File {
    pub name: &'static str,
    pub kind: &'static str,
    /// Also for who is not paired.
    pub public: bool,
    text: &'static str,
}

impl File {
    /// As a phone gets it: with the build and the protocol filled in, and without what only helps who reads the source.
    /// No text in these files may go over the end of a line.
    pub fn text(&self, build: &str) -> String {
        let lines = self.text.lines().map(str::trim_start);
        let mut out = String::with_capacity(self.text.len());
        for line in lines.filter(|line| !line.starts_with("//") && !line.starts_with("/**")) {
            out.push_str(line);
            if !line.ends_with(['{', '(', '[', ',', ';']) {
                out.push('\n');
            }
        }
        if self.kind == CSS {
            out = out
                .replace(": ", ":")
                .replace("; ", ";")
                .replace(" { ", "{");
        }
        out.replace("{build}", build)
            .replace("{proto}", &bc_proto::PROTO.to_string())
    }
}

const HTML: &str = "text/html; charset=utf-8";

macro_rules! file {
    ($name:literal, $kind:expr, $public:literal) => {
        File {
            name: $name,
            kind: $kind,
            public: $public,
            text: include_str!(concat!("page/", $name)),
        }
    };
}

pub const APP: File = file!("app.html", HTML, false);
pub const PAIR: File = file!("pair.html", HTML, true);

const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";

pub const FILES: &[File] = &[
    file!("style.css", CSS, true),
    file!("pair.js", JS, true),
    file!("app.js", JS, false),
    file!("ask.js", JS, false),
    file!("dom.js", JS, false),
    file!("format.js", JS, false),
    file!("link.js", JS, false),
    file!("markdown.js", JS, false),
    file!("model.js", JS, false),
    file!("rows.js", JS, false),
    file!("writing.js", JS, false),
];

pub fn file(name: &str) -> Option<&'static File> {
    FILES.iter().find(|file| file.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_small() {
        let size = |file: &File| file.text("0123456789abcdef").len();
        let all = FILES.iter().map(size).sum::<usize>() + size(&APP) + size(&PAIR);
        assert!(all < 60_000, "{all}");
    }

    #[test]
    fn every_file_is_known_and_nothing_comes_from_elsewhere() {
        for file in FILES.iter().chain([&APP, &PAIR]) {
            let text = file.text("b1");
            assert!(!text.contains("{build}") && !text.contains("{proto}"));
            for address in ["https://", "http://"] {
                assert!(!text.contains(address), "{}", file.name);
            }
            let named = text
                .split('"')
                .filter_map(|part| (part.strip_prefix("./")).or(part.strip_prefix("/b1/")));
            for name in named {
                assert!(super::file(name).is_some(), "{} needs {name}", file.name);
            }
        }
    }
}
