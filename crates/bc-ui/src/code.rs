//! A line at a time, with just enough context for the next line.

use Token::{Added, Call, Comment, Number, Removed, Text, Type, Word};
use std::ops::Range;

mod shell;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Token {
    Comment,
    Text,
    Word,
    Number,
    Call,
    Type,
    Option,
    Sign,
    Added,
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Span {
    start: u16,
    end: u16,
    pub token: Token,
}

impl Span {
    pub fn range(self) -> Range<usize> {
        self.start as usize..self.end as usize
    }

    pub fn after_sign(&mut self) {
        self.start += 1;
        self.end += 1;
    }

    pub fn within(self, part: &Range<usize>) -> Option<Self> {
        let r = self.range();
        (r.start < part.end && r.end > part.start).then(|| Self {
            start: r.start.saturating_sub(part.start) as u16,
            end: (r.end.min(part.end) - part.start) as u16,
            token: self.token,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Language {
    #[default]
    Plain,
    Shell,
    Rust,
    Js,
    Go,
    C,
    Python,
    Ruby,
    Sql,
    Lua,
    Data,
    Config,
    Markup,
    Css,
    Scss,
    Diff,
}

use Language::*;

impl Language {
    pub fn of(name: &str) -> Self {
        let tag = name.split([' ', ',', '{', '}']).next().unwrap_or_default();
        Self::file(tag)
    }

    pub fn file(name: &str) -> Self {
        let ext = name.rsplit([' ', '/', '.']).next().unwrap_or_default();
        match ext.to_ascii_lowercase().as_str() {
            "sh" | "bash" | "zsh" | "shell" | "fish" | "dockerfile" | "makefile" => Shell,
            "rust" | "rs" => Rust,
            "javascript" | "typescript" | "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts"
            | "cts" => Js,
            "go" => Go,
            "c" | "h" | "cc" | "cpp" | "c++" | "hpp" | "cs" | "csharp" | "c#" | "java" | "kt"
            | "kts" | "kotlin" | "swift" | "php" | "dart" | "scala" | "groovy" | "gradle"
            | "proto" | "zig" => C,
            "python" | "py" | "pyi" => Python,
            "ruby" | "rb" => Ruby,
            "sql" | "psql" | "postgresql" | "mysql" | "sqlite" => Sql,
            "lua" => Lua,
            "json" | "jsonc" | "json5" | "jsonl" | "tf" | "hcl" | "tfvars" => Data,
            "toml" | "yaml" | "yml" | "ini" | "conf" | "env" | "properties" | "service" => Config,
            "html" | "htm" | "xml" | "svg" | "vue" | "svelte" | "xaml" | "csproj" | "props"
            | "razor" | "cshtml" => Markup,
            "css" => Css,
            "scss" | "less" => Scss,
            "diff" | "patch" => Diff,
            _ => Plain,
        }
    }

    fn reserved(self, name: &str, rest: &str) -> Option<Token> {
        let (words, types) = match self {
            Rust => (
                "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while yield",
                "bool char f32 f64 i8 i16 i32 i64 i128 isize str u8 u16 u32 u64 u128 usize",
            ),
            Js => (
                "abstract as async await break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in instanceof interface keyof let new null of private protected public readonly return satisfies set static super switch this throw true try type typeof undefined var void while with yield",
                "any bigint boolean never number string symbol unknown",
            ),
            Go => (
                "break case chan const continue default defer else fallthrough false for func go goto if import interface map nil package range return select struct switch true type var",
                "any bool byte error float32 float64 int int8 int16 int32 int64 rune string uint uint8 uint16 uint32 uint64 uintptr",
            ),
            C => (
                "abstract alignas as asm async auto await break case catch class comptime const constexpr continue data default defer delete do else enum export extends extern false final finally fn for foreach fun func goto if implements import in inline interface internal is let match message namespace new null nullptr operator out override package params partial private protected pub public readonly record ref return sealed sizeof static struct super switch template this throw throws trait true try typedef typename union unsafe use using val var virtual volatile when where while yield",
                "bool boolean byte char decimal double float int long nint object sbyte short signed size_t string uint ulong unsigned ushort void",
            ),
            Python => (
                "and as assert async await break case class continue def del elif else except False finally for from global if import in is lambda match None nonlocal not or pass raise return True try while with yield",
                "bool bytes complex dict float frozenset int list object set str tuple",
            ),
            Ruby => (
                "alias and begin break case class def defined do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true undef unless until when while yield",
                "",
            ),
            Lua => (
                "and break do else elseif end false for function goto if in local nil not or repeat return then true until while",
                "",
            ),
            Sql => (
                "add all alter and as asc begin between by case check column commit constraint create database default delete desc distinct drop else end exists false foreign from full group having if in index inner insert into is join key left like limit not null offset on or order outer over primary references returning right rollback select set table then true union unique update values view when where with",
                "bigint boolean bytea char date decimal double float int integer interval json jsonb numeric real serial smallint text time timestamp timestamptz uuid varchar",
            ),
            Data | Config => ("true false null yes no", ""),
            _ => return None,
        };
        let same = |w: &str| w == name || self == Sql && w.eq_ignore_ascii_case(name);
        if types.split_ascii_whitespace().any(same) {
            return Some(Type);
        }
        let soft = "as data declare from get match message of operator record set type when";
        let follows = |c: char| c.is_alphabetic() || "_\"'{([*".contains(c);
        if !matches!(self, Rust | Sql)
            && soft.split(' ').any(same)
            && !(rest.starts_with(' ') && rest.trim_start().starts_with(follows))
        {
            return None;
        }
        words.split(' ').any(same).then_some(Word)
    }

    fn name(self, name: &str, before: &str, rest: &str) -> Option<Token> {
        let after = rest.trim_start();
        let key = after
            .strip_prefix(':')
            .is_some_and(|s| s.is_empty() || s.starts_with(char::is_whitespace));
        let data = matches!(self, Data | Config);
        let css = matches!(self, Css | Scss);
        let member = before.ends_with('.') && !before.ends_with("..") && name != "await";
        let capital = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
        if data && (key || after.starts_with('=')) || css && after.starts_with(':') {
            Some(Call)
        } else if !member && let Some(token) = self.reserved(name, rest) {
            Some(token)
        } else if rest.starts_with('(')
            || self == Rust && rest.starts_with('!') && !rest.starts_with("!=")
        {
            Some(Call)
        } else if member && self == Sql {
            None
        } else if name.len() >= 2 && name.bytes().all(capital) {
            Some(if self == Sql { Word } else { Number })
        } else {
            (!member && name.starts_with(char::is_uppercase)).then_some(Type)
        }
    }
}

#[derive(Default)]
pub(crate) struct Reader {
    lang: Language,
    until: Option<&'static str>,
    tag: Option<Token>,
    raw: Option<&'static str>,
    shell: shell::State,
}

struct Line<'a> {
    text: &'a str,
    at: usize,
    spans: Vec<Span>,
}

impl<'a> Line<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn verbatim(&self) -> bool {
        let before = &self.text[..self.at];
        before.ends_with('@') || before.ends_with("@$")
    }

    fn take(&mut self, len: usize, token: Option<Token>) {
        if let Some(token) = token.filter(|_| len > 0) {
            self.spans.push(Span {
                start: self.at as u16,
                end: (self.at + len) as u16,
                token,
            });
        }
        self.at += len;
    }
}

fn prefix(text: &str, keep: impl Fn(char) -> bool) -> usize {
    text.len() - text.trim_start_matches(keep).len()
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Reader {
    pub fn new(lang: Language) -> Self {
        Self {
            lang,
            ..Self::default()
        }
    }

    pub fn line(&mut self, text: &str) -> Box<[Span]> {
        if self.lang == Plain || text.len() > 10 * 1024 {
            return Box::default();
        }
        let mut line = Line {
            text,
            at: 0,
            spans: vec![],
        };
        match self.lang {
            Shell => self.shell.read(&mut line),
            Diff => {
                let token = match text.as_bytes() {
                    [b'+', ..] => Added,
                    [b'-', ..] => Removed,
                    [b'@', b'@', ..] => Comment,
                    _ => return Box::default(),
                };
                line.take(text.len(), Some(token));
            }
            _ => {
                let first = prefix(text, char::is_whitespace);
                while line.at < text.len() {
                    match self.until {
                        Some(end) => self.quoted(&mut line, end, 0),
                        None if self.lang == Markup => self.markup(&mut line),
                        None => self.code(&mut line, first),
                    }
                }
            }
        }
        line.spans.into_boxed_slice()
    }

    fn quoted(&mut self, line: &mut Line, end: &'static str, from: usize) {
        let s = line.rest();
        let comment = matches!(end, "-->" | "*/" | "]]");
        let verbatim = self.lang == C && end == "\"" && (from == 0 || line.verbatim());
        let doubled = !comment && (self.lang == Sql || verbatim);
        let escape = !comment
            && !doubled
            && !matches!((self.lang, end), (Markup, _) | (Config, "'") | (Go, "`"));
        let mut i = from;
        let mut closed = false;
        while i < s.len() {
            if s[i..].starts_with(end) {
                i += end.len();
                if doubled && s[i..].starts_with(end) {
                    i += end.len();
                    continue;
                }
                closed = true;
                break;
            }
            if escape && s.as_bytes()[i] == b'\\' {
                i += 1;
            }
            i = s.ceil_char_boundary(i + 1);
        }
        let token = match self.lang {
            _ if comment => Comment,
            Data | Config if s[i..].trim_start().starts_with([':', '=']) => Call,
            _ => Text,
        };
        let multi = end.len() > 1
            || verbatim
            || self.lang == Markup
            || end == "`" && matches!(self.lang, Js | Go);
        self.until = (!closed && multi).then_some(end);
        line.take(i, Some(token));
    }

    fn markup(&mut self, line: &mut Line) {
        let s = line.rest();
        if let Some(end) = self.raw.filter(|_| self.tag.is_none()) {
            let n = s.find(end).unwrap_or(s.len());
            if n > 0 {
                return line.take(n, None);
            }
            self.raw = None;
        }
        if s.starts_with("<!--") {
            return self.quoted(line, "-->", 4);
        }
        let c = s.as_bytes()[0];
        if c == b'<' && s[1..].starts_with(|c: char| c.is_alphabetic() || "/!?".contains(c)) {
            self.tag = Some(Call);
            let name = &s[1..];
            self.raw = match &name[..prefix(name, |c| ident(c) || ".:-".contains(c))] {
                "script" => Some("</script"),
                "style" => Some("</style"),
                _ => None,
            };
        } else if c == b'>' {
            self.tag = None;
        } else if let Some(token) = self.tag {
            if token != Text && s.starts_with("/>") {
                self.raw = None;
            } else if c == b'=' {
                self.tag = Some(Text);
            } else if c == b'"' || c == b'\'' {
                self.tag = Some(Type);
                return self.quoted(line, if c == b'"' { "\"" } else { "'" }, 1);
            } else {
                let len = prefix(s, |c| {
                    ident(c)
                        || ".:-".contains(c)
                        || token == Text && !c.is_whitespace() && !"><".contains(c)
                });
                if len > 0 {
                    self.tag = Some(Type);
                    return line.take(len, Some(token));
                }
            }
        }
        line.take(s.ceil_char_boundary(1), None);
    }

    fn code(&mut self, line: &mut Line, first: usize) {
        let s = line.rest();
        let lang = self.lang;
        let data = matches!(lang, Data | Config);
        let css = matches!(lang, Css | Scss);
        let before = line.text[..line.at].chars().next_back();
        let slash = matches!(lang, Rust | Js | Go | C | Scss);
        let comment = match lang {
            Python | Ruby => s.starts_with('#'),
            Sql | Lua => s.starts_with("--"),
            Data | Config => {
                lang == Config && line.at == first && s.starts_with(';')
                    || before.is_none_or(char::is_whitespace)
                        && (s.starts_with('#') || lang == Data && s.starts_with("//"))
            }
            _ => slash && s.starts_with("//"),
        };
        if lang == Lua && s.starts_with("--[[") {
            return self.quoted(line, "]]", 4);
        }
        if comment {
            return line.take(s.len(), Some(Comment));
        }
        if (slash || matches!(lang, Css | Sql | Data)) && s.starts_with("/*") {
            return self.quoted(line, "*/", 2);
        }
        if lang == Config
            && line.at == first
            && s.starts_with('[')
            && s[1 + usize::from(s.starts_with("[["))..].starts_with(char::is_alphabetic)
            && s.trim_end().ends_with(']')
            && !s.contains(',')
        {
            return line.take(s.trim_end().len(), Some(Type));
        }
        let c = s.chars().next().unwrap_or_default();
        let lifetime = lang == Rust
            && c == '\''
            && s[1..].starts_with(ident)
            && !s[s.ceil_char_boundary(2)..].starts_with('\'');
        if !lifetime && !(data && before.is_some_and(char::is_alphanumeric)) {
            let triple = matches!(lang, Python | Config) || lang == C && !line.verbatim();
            let quote = match c {
                '"' if triple && s.starts_with("\"\"\"") => "\"\"\"",
                '\'' if lang == Python && s.starts_with("'''") => "'''",
                '"' => "\"",
                '\'' => "'",
                '`' => "`",
                _ => "",
            };
            if !quote.is_empty() {
                return self.quoted(line, quote, quote.len());
            }
        }
        if css && matches!(c, '#' | '@') {
            let len = 1 + prefix(&s[1..], |c| ident(c) || c == '-');
            return line.take(len, Some(if c == '#' { Number } else { Word }));
        }
        if c.is_ascii_digit()
            || c == '-' && (css || data) && s[1..].starts_with(|c: char| c.is_ascii_digit())
        {
            let sign = usize::from(c == '-');
            let mut n = sign + prefix(&s[sign..], ident);
            if s[n..].starts_with('.') && s[n + 1..].starts_with(|c: char| c.is_ascii_digit()) {
                n += 1 + prefix(&s[n + 1..], ident);
            }
            return line.take(n, Some(Number));
        }
        let n = prefix(s, |c| {
            ident(c) || (data || css) && c == '-' || data && c == '.'
        });
        if n == 0 {
            line.take(c.len_utf8(), None);
        } else {
            let token = lang.name(&s[..n], &line.text[..line.at], &s[n..]);
            let bang = token == Some(Call) && lang == Rust && s[n..].starts_with('!');
            line.take(n + usize::from(bang), token);
        }
    }
}
