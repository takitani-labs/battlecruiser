//! The page, as it lies in `page/`. There is no build step: a phone gets these files.

use http_body_util::Full;
use hyper::Response;
use hyper::body::Bytes;
use hyper::header::{self, HeaderValue};

pub type Answer = Response<Full<Bytes>>;

pub struct File {
    pub name: &'static str,
    pub kind: &'static str,
    /// Also for who is not paired.
    pub public: bool,
    text: &'static str,
}

impl File {
    /// As a phone gets it: with the build and the protocol filled in, and without what only helps who reads the source.
    /// No text in these files may go over the end of a line, or hold what is made shorter here.
    pub fn text(&self, build: &str) -> String {
        let lines = self.text.lines().map(str::trim_start);
        let mut out = String::with_capacity(self.text.len());
        for line in lines.filter(|line| !line.starts_with("//") && !line.starts_with("/**")) {
            out.push_str(line);
            if !line.is_empty() && !line.ends_with(['{', '(', '[', ',', ';']) {
                out.push('\n');
            }
        }
        if self.kind == CSS {
            for sign in [":", ";", ","] {
                out = out.replace(&format!("{sign} "), sign);
            }
            out = out
                .replace(" { ", "{")
                .replace(" > ", ">")
                .replace('\n', "")
                .replace(";}", "}");
        }
        if self.kind == JS {
            for sign in ["=", "=>", "===", "!==", "&&", "||", "??", "?", ":"] {
                out = out.replace(&format!(" {sign} "), sign);
            }
            out = out
                .replace(") {", "){")
                .replace("if (", "if(")
                .replace("{ ", "{")
                .replace(" }", "}");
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
const SW: File = file!("sw.js", JS, true);

const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";
const MANIFEST: &str = "application/manifest+json";
const PNG: &str = "image/png";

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
    file!("notify.js", JS, false),
    file!("rows.js", JS, false),
    file!("voice.js", JS, false),
    file!("writing.js", JS, false),
];

/// Files at a fixed address, for everybody, without a build in their content.
pub fn fixed(path: &str) -> Option<Answer> {
    let (kind, body): (&str, Bytes) = match path {
        "/manifest.json" => (
            MANIFEST,
            Bytes::from_static(include_bytes!("page/manifest.json")),
        ),
        "/sw.js" => (JS, Bytes::from(SW.text(""))),
        "/icon-192.png" => (PNG, Bytes::from_static(include_bytes!("page/icon-192.png"))),
        "/icon-512.png" => (PNG, Bytes::from_static(include_bytes!("page/icon-512.png"))),
        "/icon-mask.png" => (
            PNG,
            Bytes::from_static(include_bytes!("page/icon-mask.png")),
        ),
        "/badge.png" => (PNG, Bytes::from_static(include_bytes!("page/badge.png"))),
        _ => return None,
    };
    let mut answer = Response::new(Full::new(body));
    let headers = answer.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    if kind == PNG {
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("max-age=604800"),
        );
    }
    Some(answer)
}

/// What every answer says to the browser. `socket` is the full WebSocket address, or empty.
pub fn guard(mut answer: Answer, socket: &str) -> Answer {
    // Some browsers do not count a WebSocket as 'self'.
    let connect = match socket {
        "" => "'self'".to_owned(),
        socket => format!("'self' {socket}"),
    };
    let policy = format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
         manifest-src 'self'; connect-src {connect}; base-uri 'none'; form-action 'none'; \
         frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types worker"
    );
    let headers = answer.headers_mut();
    if let Ok(policy) = HeaderValue::try_from(policy) {
        headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    for (name, value) in [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (
            header::HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    let nothing = HeaderValue::from_static("no-store");
    headers.entry(header::CACHE_CONTROL).or_insert(nothing);
    answer
}

pub fn file(name: &str) -> Option<&'static File> {
    FILES.iter().find(|file| file.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_small() {
        let size = |file: &File| file.text("18f457550885dec9-47f6188").len();
        // What a phone that is paired loads.
        let files = FILES.iter().filter(|file| file.name != "pair.js");
        let all = files.map(size).sum::<usize>() + size(&APP);
        assert!(all < 76_800, "{all}");
    }

    #[test]
    fn every_file_is_known_and_nothing_comes_from_elsewhere() {
        for file in FILES.iter().chain([&APP, &PAIR, &SW]) {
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
