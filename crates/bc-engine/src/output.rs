/// Remove terminal escapes and resolve progress lines that overwrite themselves.
pub fn plain_output(text: &str) -> String {
    if !text.contains(['\r', '\x1b', '\x08', '\u{9b}', '\u{9d}']) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut line = Vec::new();
    let mut column = 0usize;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                out.extend(line.drain(..));
                out.push('\n');
                column = 0;
            }
            '\r' => column = 0,
            '\x08' => column = column.saturating_sub(1),
            '\x1b' | '\u{9b}' | '\u{9d}' => {
                let code = match c {
                    '\u{9b}' => Some('['),
                    '\u{9d}' => Some(']'),
                    _ => chars.next(),
                };
                match code {
                    Some('[') => {
                        let mut mode = '0';
                        for next in chars.by_ref() {
                            if ('@'..='~').contains(&next) {
                                if next == 'K' {
                                    if mode == '2' {
                                        line.clear();
                                        line.resize(column, ' ');
                                    } else if mode == '0' {
                                        line.truncate(column);
                                    }
                                }
                                break;
                            }
                            mode = next;
                        }
                    }
                    Some(']' | 'P' | 'X' | '^' | '_') => {
                        let mut escape = false;
                        for next in chars.by_ref() {
                            if matches!(next, '\x07' | '\u{9c}') || (escape && next == '\\') {
                                break;
                            }
                            escape = next == '\x1b';
                        }
                    }
                    Some(' '..='/') => {
                        chars.find(|c| !(' '..='/').contains(c));
                    }
                    _ => {}
                }
            }
            _ => {
                if let Some(slot) = line.get_mut(column) {
                    *slot = c;
                } else {
                    line.push(c);
                }
                column += 1;
            }
        }
    }
    out.extend(line);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_links_and_short_escapes() {
        assert_eq!(plain_output("\x1b[1;32mgreen\x1b[0m\x1b(B\x1b7!"), "green!");
        assert_eq!(
            plain_output("\x1b]0;title\x07\x1b]8;;https://host\x1b\\link\x1b]8;;\x07"),
            "link"
        );
        assert_eq!(plain_output("ok\x1b[3"), "ok");
    }

    #[test]
    fn carriage_return_moves_to_the_first_column() {
        assert_eq!(plain_output("olá\rX\r\nabc\r1234\n"), "Xlá\n1234\n");
        assert_eq!(plain_output("progress\r10%\r\x1b[2Kdone\r"), "done");
        assert_eq!(plain_output("long\rOK\x1b[K\nab\x08c"), "OK\nac");
    }
}
