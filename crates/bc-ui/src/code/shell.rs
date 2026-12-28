use super::{Line, Token, ident, prefix};
use Mode::*;
use Token::{Call, Comment, Number, Sign, Text, Word};
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct State {
    here: VecDeque<(String, bool)>,
    stack: Vec<Command>,
    cmd: Command,
    sum: Sum,
}

/// What is open of an arithmetic expression.
#[derive(Clone, Copy, Default)]
struct Sum {
    parentheses: usize,
    quote: u8,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Program,
    Declare,
    Argument,
    Array,
    Test,
}

#[derive(Default)]
struct Command {
    mode: Mode,
    // A word can have several parts, as in NAME="a"$b.
    inside: bool,
    quote: u8,
    end: u8,
    wants_in: bool,
}

fn operator(c: char) -> bool {
    "|&;()<>".contains(c)
}

fn separator(c: char) -> bool {
    c.is_whitespace() || operator(c)
}

/// Where the expression ends, and what stays open at the end of the line.
fn arithmetic(s: &str, mut sum: Sum) -> (usize, Sum) {
    let mut bytes = s.bytes().enumerate();
    while let Some((i, b)) = bytes.next() {
        match b {
            b'\\' if sum.quote != b'\'' => {
                bytes.next();
            }
            _ if sum.quote != 0 => {
                if b == sum.quote {
                    sum.quote = 0;
                }
            }
            b'\'' | b'"' => sum.quote = b,
            b'(' => sum.parentheses += 1,
            b')' if sum.parentheses <= 1 => return (i + 1, Sum::default()),
            b')' => sum.parentheses -= 1,
            _ => {}
        }
    }
    (s.len(), sum)
}

fn braces(s: &str) -> usize {
    let mut open = 0;
    let mut bytes = s.bytes().enumerate();
    while let Some((i, b)) = bytes.next() {
        match b {
            b'\\' => {
                bytes.next();
            }
            b'{' if s[..i].ends_with('$') => open += 1,
            b'}' if open == 1 => return i + 1,
            b'}' => open -= 1,
            _ => {}
        }
    }
    s.len()
}

fn variable(s: &str) -> (usize, Sum) {
    let end = match s.as_bytes().get(1) {
        Some(b'{') => braces(s),
        Some(b'(') if s.starts_with("$((") => {
            let (end, sum) = arithmetic(&s[1..], Sum::default());
            return (1 + end, sum);
        }
        Some(b'0'..=b'9' | b'?' | b'@' | b'#' | b'*' | b'!' | b'-' | b'$') => 2,
        _ => 1 + prefix(&s[1..], ident),
    };
    (end, Sum::default())
}

impl State {
    pub fn read(&mut self, line: &mut Line) {
        if self.sum.parentheses == 0
            && let Some((word, tabs)) = self.here.front()
        {
            if line.text == word || *tabs && line.text.trim_start_matches('\t') == word {
                self.here.pop_front();
            }
            return;
        }
        while line.at < line.text.len() {
            let s = line.rest();
            let b = s.as_bytes()[0];
            let cmd = &mut self.cmd;
            if self.sum.parentheses > 0 {
                let (n, sum) = arithmetic(s, self.sum);
                self.sum = sum;
                cmd.part();
                line.take(n, Some(Number));
                continue;
            }
            let plain = cmd.quote == 0;
            let start = plain && !cmd.inside;
            if plain && s.starts_with(char::is_whitespace) {
                cmd.inside = false;
                line.at += s.ceil_char_boundary(1);
                continue;
            }
            // Behind a parenthesis it can begin a pattern.
            if start
                && b == b'#'
                && !(cmd.mode == Test && line.text[..line.at].ends_with(['(', '|']))
            {
                line.take(s.len(), Some(Comment));
                break;
            }
            if plain && cmd.end != 0 && cmd.end == b {
                self.cmd = self.stack.pop().unwrap_or_default();
                line.take(1, Some(Sign));
                continue;
            }
            let (var, sum) = if b == b'$' && cmd.quote != b'\'' {
                variable(s)
            } else if start && cmd.mode != Array && s.starts_with("((") {
                arithmetic(s, Sum::default())
            } else {
                (0, Sum::default())
            };
            if var > 1 {
                self.sum = sum;
                cmd.part();
                line.take(var, Some(Number));
            } else if cmd.quote != b'\'' && (s.starts_with("$(") || b == b'`' || b == b'(' && plain)
            {
                if b != b'(' {
                    cmd.part();
                }
                if self.stack.len() < 24 {
                    let test = b == b'(' && cmd.mode == Test;
                    self.stack.push(std::mem::take(cmd));
                    cmd.end = if b == b'`' { b } else { b')' };
                    if test {
                        cmd.mode = Test;
                    }
                    if b == b'(' && line.text[..line.at].ends_with('=') {
                        cmd.mode = Array;
                    }
                }
                line.take(if b == b'$' { 2 } else { 1 }, Some(Sign));
            } else if cmd.quote != 0 || matches!(b, b'\'' | b'"') {
                cmd.quoted(line);
            } else if b == b'\\' {
                if s.len() == 1 {
                    return;
                }
                cmd.part();
                line.at += s.ceil_char_boundary(2);
            } else {
                let digits = prefix(s, |c| c.is_ascii_digit());
                let fd = start && s[digits..].starts_with(['<', '>']);
                if s.starts_with(operator) || fd {
                    self.sign(line, digits);
                } else {
                    cmd.word(line);
                }
            }
        }
        if self.cmd.quote == 0 && self.sum.parentheses == 0 {
            self.cmd.restart();
            self.cmd.inside = false;
        }
    }

    fn sign(&mut self, line: &mut Line, digits: usize) {
        let s = &line.rest()[digits..];
        let op = [
            "<<<", "<<-", "&>>", "|&", "&&", "||", ";;", ">>", "<<", "<>", ">&", "<&", "&>", ">|",
        ]
        .into_iter()
        .find(|op| s.starts_with(op))
        .unwrap_or(&s[..1]);
        self.cmd.inside = false;
        if op.starts_with(['|', ';', '&', ')']) && !op.starts_with("&>") {
            self.cmd.restart();
        }
        let to = if matches!(op, ">&" | "<&") {
            prefix(&s[2..], |c| c.is_ascii_digit() || c == '-')
        } else {
            0
        };
        line.take(digits + op.len() + to, Some(Sign));
        if matches!(op, "<<" | "<<-") {
            let rest = line.rest();
            let s = rest.trim_start();
            let (mut n, mut word, mut quote) = (s.len(), String::new(), None);
            let mut chars = s.char_indices();
            while let Some((i, c)) = chars.next() {
                match c {
                    _ if quote == Some(c) => quote = None,
                    _ if quote.is_some() => word.push(c),
                    '\'' | '"' => quote = Some(c),
                    '\\' => word.extend(chars.next().map(|(_, c)| c)),
                    _ if separator(c) => {
                        n = i;
                        break;
                    }
                    _ => word.push(c),
                }
            }
            if !word.is_empty() {
                self.here.push_back((word, op == "<<-"));
                line.at += rest.len() - s.len();
                line.take(n, Some(Text));
            }
        }
    }
}

impl Command {
    fn restart(&mut self) {
        if !matches!(self.mode, Array | Test) {
            self.mode = Program;
        }
    }

    fn part(&mut self) {
        if !self.inside && self.mode == Program {
            self.mode = Argument;
        }
        self.inside = true;
    }

    fn quoted(&mut self, line: &mut Line) {
        self.part();
        let s = line.rest().as_bytes();
        let mut n = 0;
        if self.quote == 0 {
            self.quote = s[0];
            n = 1;
        }
        while n < s.len() {
            let b = s[n];
            if self.quote == b'"' {
                if b == b'`'
                    || b == b'$'
                        && (s.get(n + 1) == Some(&b'(') || variable(&line.rest()[n..]).0 > 1)
                {
                    break;
                }
                if b == b'\\' {
                    n = (n + 2).min(s.len());
                    continue;
                }
            }
            n += 1;
            if b == self.quote {
                self.quote = 0;
                break;
            }
        }
        line.take(n, Some(Text));
    }

    fn word(&mut self, line: &mut Line) {
        let s = line.rest();
        let n = prefix(s, |c| !separator(c) && !"'\"`$\\".contains(c)).max(1);
        let word = &s[..n];
        let start = !self.inside;
        self.inside = true;
        if start
            && matches!(self.mode, Program | Declare)
            && let Some((set, _)) = word.split_once('=')
            && let name = set.strip_suffix('+').unwrap_or(set)
            && name.starts_with(|c: char| c == '_' || c.is_alphabetic())
            && name.chars().all(ident)
        {
            line.take(name.len(), Some(Number));
            return line.take(set.len() + 1 - name.len(), Some(Sign));
        }
        if start && word.starts_with('-') {
            let end = word.find('=').unwrap_or(n);
            return line.take(end, Some(Token::Option));
        }
        let whole = n == s.len() || s[n..].starts_with(separator);
        if word.as_bytes()[0].is_ascii_digit() {
            let before = &line.text[..line.at];
            let value = start || before.ends_with('=') && !before.ends_with("\\=");
            let number = whole && value && word.bytes().all(|b| b.is_ascii_digit());
            return line.take(n, number.then_some(Number));
        }
        let (token, mode) = match word {
            _ if !start => (None, self.mode),
            "{" | "}" if whole && !matches!(self.mode, Array | Test) => (Some(Sign), Program),
            "]]" if whole && self.mode == Test => (None, Argument),
            "in" if self.wants_in => (Some(Word), Argument),
            _ if self.mode != Program => (None, self.mode),
            "!" => (Some(Sign), Program),
            "[[" if whole => (Some(Call), Test),
            "do" | "then" | "else" | "elif" | "if" | "while" | "until" => (Some(Word), Program),
            "sudo" | "env" | "exec" | "xargs" | "nohup" | "time" | "command" | "nice"
            | "timeout" => (Some(Call), Program),
            "export" | "local" | "declare" | "readonly" => (Some(Word), Declare),
            "fi" | "for" | "done" | "case" | "esac" | "function" | "select" | "return" | "set" => {
                (Some(Word), Argument)
            }
            _ => (Some(Call), Argument),
        };
        if token.is_some() && mode == Argument {
            self.wants_in = matches!(word, "for" | "case");
        }
        self.mode = mode;
        line.take(n, token);
    }
}
