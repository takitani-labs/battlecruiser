use super::*;
use Token::{Option as Flag, Sign};

fn check(reader: &mut Reader, line: &str, expected: &[(&str, Token)]) {
    let spans = reader.line(line);
    let actual: Vec<_> = spans.iter().map(|s| (&line[s.range()], s.token)).collect();
    assert_eq!(actual, expected, "{line:?}");
}

#[test]
fn tags_and_paths() {
    for (names, lang) in [
        ("sh bash zsh shell fish dockerfile makefile", Shell),
        ("rust rs", Rust),
        ("javascript typescript js jsx mjs cjs ts tsx mts cts", Js),
        ("go", Go),
        (
            "c h cc cpp c++ hpp cs csharp c# java kt kts kotlin swift php dart scala groovy gradle proto zig",
            C,
        ),
        ("python py pyi", Python),
        ("ruby rb", Ruby),
        ("sql psql postgresql mysql sqlite", Sql),
        ("lua", Lua),
        ("json jsonc json5 jsonl tf hcl tfvars", Data),
        ("toml yaml yml ini conf env properties service", Config),
        (
            "html htm xml svg vue svelte xaml csproj props razor cshtml",
            Markup,
        ),
        ("css", Css),
        ("scss less", Scss),
        ("diff patch", Diff),
        ("console text txt output unknown", Plain),
    ] {
        for name in names.split_whitespace() {
            assert_eq!(Language::of(name), lang, "{name}");
            let path = format!("dir.with.dot/a.{}{{1,2}}", name.to_uppercase());
            assert_eq!(Language::of(&path), lang, "{path}");
        }
    }
    assert_eq!(Language::of("src/main.rs ignore"), Rust);
    assert_eq!(Language::of("rust,ignore"), Rust);
    assert_eq!(Language::of(""), Plain);
    for path in ["src/my module.rs", "a,b.rs", "src/{a}.rs", "Read a,b.rs"] {
        assert_eq!(Language::file(path), Rust);
    }
    assert_eq!(Language::file("rust,ignore"), Plain);
}

#[test]
fn tokens_in_source_and_data() {
    type Case = (Language, &'static str, &'static [(&'static str, Token)]);
    let cases: &[Case] = &[
        (Plain, "let n = 123; /* comment */", &[]),
        (
            Rust,
            "fn go<'a>(x: &'a str, n: u32) { println!(\"x\"); a!=b }",
            &[
                ("fn", Word),
                ("str", Type),
                ("u32", Type),
                ("println!", Call),
                ("\"x\"", Text),
            ],
        ),
        (
            Rust,
            r#"let c = 'a'; other('\n', 0x1f, 1_000u64, 3.14, 計2)"#,
            &[
                ("let", Word),
                ("'a'", Text),
                ("other", Call),
                (r"'\n'", Text),
                ("0x1f", Number),
                ("1_000u64", Number),
                ("3.14", Number),
            ],
        ),
        (
            Js,
            "const v: number = new Person(MAX_2); // 1",
            &[
                ("const", Word),
                ("number", Type),
                ("new", Word),
                ("Person", Call),
                ("MAX_2", Number),
                ("// 1", Comment),
            ],
        ),
        (
            Go,
            "func test(s string) error { return nil }",
            &[
                ("func", Word),
                ("test", Call),
                ("string", Type),
                ("error", Type),
                ("return", Word),
                ("nil", Word),
            ],
        ),
        (
            C,
            "class Thing { int n2; /* ... */ };",
            &[
                ("class", Word),
                ("Thing", Type),
                ("int", Type),
                ("/* ... */", Comment),
            ],
        ),
        (
            Python,
            r#"return f"one\"two" + r"x" # end"#,
            &[
                ("return", Word),
                (r#""one\"two""#, Text),
                ("\"x\"", Text),
                ("# end", Comment),
            ],
        ),
        (
            Ruby,
            "def work(x) # ...",
            &[("def", Word), ("work", Call), ("# ...", Comment)],
        ),
        (
            Sql,
            "SeLEct 'it''s' FROM t -- here",
            &[
                ("SeLEct", Word),
                ("'it''s'", Text),
                ("FROM", Word),
                ("-- here", Comment),
            ],
        ),
        (
            Lua,
            "local a = true -- b",
            &[("local", Word), ("true", Word), ("-- b", Comment)],
        ),
        (
            Data,
            r#"{"one" :1, 'a-b'=false, k.dot: null}"#,
            &[
                ("\"one\"", Call),
                ("1", Number),
                ("'a-b'", Call),
                ("false", Word),
                ("k.dot", Call),
                ("null", Word),
            ],
        ),
        (
            Data,
            "site-url: http://host#top it's ok; yes # no",
            &[("site-url", Call), ("yes", Word), ("# no", Comment)],
        ),
        (
            Data,
            "a.b-c = no // hi",
            &[("a.b-c", Call), ("no", Word), ("// hi", Comment)],
        ),
        (Data, "  ; plain", &[]),
        (Config, "  ; plain", &[("; plain", Comment)]),
        (
            Config,
            "url = //host # ok",
            &[("url", Call), ("# ok", Comment)],
        ),
        (Data, "key:", &[("key", Call)]),
        (Data, r#"[ {"a": 1} ]"#, &[("\"a\"", Call), ("1", Number)]),
        (Data, r#"["x"]"#, &[("\"x\"", Text)]),
        (Data, "[abc]", &[]),
        (
            Sql,
            "t.FROM t.Name t.text t.ROWS t.call()",
            &[("call", Call)],
        ),
        (Config, "[table.x]", &[("[table.x]", Type)]),
        (Config, " [[entry]] ", &[("[[entry]]", Type)]),
        (Config, "[1]", &[("1", Number)]),
        (Config, "[abc, def]", &[]),
        (Config, "[[[abc]]]", &[]),
        (Data, "it's 155's yes", &[("155", Number), ("yes", Word)]),
        (Config, "155's true", &[("155", Number), ("true", Word)]),
        (
            Sql,
            "SELECT DISTINCT ABS(x), NOW(), ROWS",
            &[
                ("SELECT", Word),
                ("DISTINCT", Word),
                ("ABS", Call),
                ("NOW", Call),
                ("ROWS", Word),
            ],
        ),
        (
            Rust,
            "let error, list, object, set, short",
            &[("let", Word)],
        ),
        (Js, "let error, list, object, set, short", &[("let", Word)]),
        (
            Rust,
            "u64 str bool int float",
            &[("u64", Type), ("str", Type), ("bool", Type)],
        ),
        (
            Js,
            "any bigint string int bool",
            &[("any", Type), ("bigint", Type), ("string", Type)],
        ),
        (
            Go,
            "rune error uintptr str",
            &[("rune", Type), ("error", Type), ("uintptr", Type)],
        ),
        (
            C,
            "object short size_t list",
            &[("object", Type), ("short", Type), ("size_t", Type)],
        ),
        (
            Python,
            "list set dict string",
            &[("list", Type), ("set", Type), ("dict", Type)],
        ),
        (
            Sql,
            "INTEGER VaRChar text",
            &[("INTEGER", Type), ("VaRChar", Type), ("text", Type)],
        ),
        (
            Js,
            "map.get(k) text.match(x) promise.catch(f) kind.type",
            &[("get", Call), ("match", Call), ("catch", Call)],
        ),
        (
            Rust,
            "x.match(y) x.u32 x.Value x.await x..true",
            &[("match", Call), ("await", Word), ("true", Word)],
        ),
        (
            Js,
            "const data = x; { type, from: 1 } return type;",
            &[("const", Word), ("1", Number), ("return", Word)],
        ),
        (
            Js,
            "import a from \"b\"; type A = B",
            &[
                ("import", Word),
                ("from", Word),
                ("\"b\"", Text),
                ("type", Word),
                ("A", Type),
                ("B", Type),
            ],
        ),
        (
            Js,
            "get() set() as 2 of; declare _a",
            &[
                ("get", Call),
                ("set", Call),
                ("2", Number),
                ("declare", Word),
            ],
        ),
        (Python, "match x: match = x", &[("match", Word)]),
        (
            C,
            "data class X; message = x; when (x) operator *",
            &[
                ("data", Word),
                ("class", Word),
                ("X", Type),
                ("when", Word),
                ("operator", Word),
            ],
        ),
        (
            C,
            "record Foo readonly out ref params partial object",
            &[
                ("record", Word),
                ("Foo", Type),
                ("readonly", Word),
                ("out", Word),
                ("ref", Word),
                ("params", Word),
                ("partial", Word),
                ("object", Type),
            ],
        ),
        (
            Sql,
            r"SELECT '\' FROM t",
            &[("SELECT", Word), (r"'\'", Text), ("FROM", Word)],
        ),
        (
            Config,
            r"path = '\' # end",
            &[("path", Call), (r"'\'", Text), ("# end", Comment)],
        ),
        (
            Markup,
            r#"<p a="\" b='x'>"#,
            &[
                ("p", Call),
                ("a", Type),
                (r#""\""#, Text),
                ("b", Type),
                ("'x'", Text),
            ],
        ),
        (Markup, "if (i < n) <b>hi</b>", &[("b", Call), ("b", Call)]),
        (
            Css,
            "@media { font-size: 4px; color: #fff; } // no",
            &[
                ("@media", Word),
                ("font-size", Call),
                ("4px", Number),
                ("color", Call),
                ("#fff", Number),
            ],
        ),
        (Scss, "p { // note", &[("// note", Comment)]),
        (Diff, "+let a", &[("+let a", Added)]),
        (Diff, "-12", &[("-12", Removed)]),
        (Diff, "@@ -1 +2 @@", &[("@@ -1 +2 @@", Comment)]),
        (Diff, " 12", &[]),
    ];
    for (lang, line, want) in cases {
        check(&mut Reader::new(*lang), line, want);
    }
}

#[test]
fn comments_tags_and_strings_continue_only_where_the_language_allows_it() {
    for (language, open, close, token) in [
        (Rust, "/*", "*/", Comment),
        (Data, "/*", "*/", Comment),
        (C, "\"\"\"", "\"\"\"", Text),
        (Lua, "--[[", "]]", Comment),
        (Python, "'''", "'''", Text),
        (Python, "\"\"\"", "\"\"\"", Text),
        (Config, "\"\"\"", "\"\"\"", Text),
        (Go, "`", "`", Text),
        (Js, "`", "`", Text),
    ] {
        let mut reader = Reader::new(language);
        check(&mut reader, open, &[(open, token)]);
        check(&mut reader, "12 '\\", &[("12 '\\", token)]);
        check(
            &mut reader,
            &format!("{close} 2"),
            &[(close, token), ("2", Number)],
        );
    }
    let mut config = Reader::new(Config);
    check(&mut config, "- packages/*", &[]);
    check(
        &mut config,
        "enabled: true",
        &[("enabled", Call), ("true", Word)],
    );
    let mut go = Reader::new(Go);
    check(&mut go, "`\\`", &[("`\\`", Text)]);
    check(&mut go, "var x int", &[("var", Word), ("int", Type)]);
    for prefix in ["@", "$@", "@$"] {
        let mut reader = Reader::new(C);
        check(
            &mut reader,
            &format!("{prefix}\"\"\"a"),
            &[("\"\"\"a", Text)],
        );
        check(
            &mut reader,
            "b\"\"c\\\"; int",
            &[("b\"\"c\\\"", Text), ("int", Type)],
        );
    }
    let mut reader = Reader::new(Rust);
    check(&mut reader, "\"hi\\", &[("\"hi\\", Text)]);
    check(&mut reader, "let", &[("let", Word)]);
    let mut reader = Reader::new(Markup);
    check(&mut reader, "Text <my-tag", &[("my-tag", Call)]);
    check(&mut reader, " x:y=\"hi", &[("x:y", Type), ("\"hi", Text)]);
    check(
        &mut reader,
        "there\" n=abc>n=1 <!-- a",
        &[
            ("there\"", Text),
            ("n", Type),
            ("abc", Text),
            ("<!-- a", Comment),
        ],
    );
    check(
        &mut reader,
        "end --> hi </my-tag>",
        &[("end -->", Comment), ("my-tag", Call)],
    );
    for tag in ["script", "style"] {
        check(
            &mut reader,
            &format!("<{tag}/><b>"),
            &[(tag, Call), ("b", Call)],
        );
        check(
            &mut reader,
            &format!("<{tag} a=/><b></{tag}>"),
            &[(tag, Call), ("a", Type), ("/", Text), (tag, Call)],
        );
        check(&mut reader, &format!("<{tag}"), &[(tag, Call)]);
        check(
            &mut reader,
            " type='x'><!-- if (i < n)",
            &[("type", Type), ("'x'", Text)],
        );
        check(&mut reader, "<x a=\"", &[]);
        check(
            &mut reader,
            &format!("</{tag}><b>"),
            &[(tag, Call), ("b", Call)],
        );
    }
}

#[test]
fn shell_commands() {
    let cases: &[(&str, &[(&str, Token)])] = &[
        (
            "f() { local a=1; echo x; }",
            &[
                ("f", Call),
                ("(", Sign),
                (")", Sign),
                ("{", Sign),
                ("local", Word),
                ("a", Number),
                ("=", Sign),
                ("1", Number),
                (";", Sign),
                ("echo", Call),
                (";", Sign),
                ("}", Sign),
            ],
        ),
        (
            "function g { echo {} ${x} || { ls; }",
            &[
                ("function", Word),
                ("{", Sign),
                ("echo", Call),
                ("${x}", Number),
                ("||", Sign),
                ("{", Sign),
                ("ls", Call),
                (";", Sign),
                ("}", Sign),
            ],
        ),
        (
            "a=(x y z) a+=(x) PATH+=:x",
            &[
                ("a", Number),
                ("=", Sign),
                ("(", Sign),
                (")", Sign),
                ("a", Number),
                ("+=", Sign),
                ("(", Sign),
                (")", Sign),
                ("PATH", Number),
                ("+=", Sign),
            ],
        ),
        (
            "FOO=1 BAR=1.png echo 150fc73 2026-12-28 127.0.0.1 1,75p 1.png 10GB HEAD~2 3",
            &[
                ("FOO", Number),
                ("=", Sign),
                ("1", Number),
                ("BAR", Number),
                ("=", Sign),
                ("echo", Call),
                ("3", Number),
            ],
        ),
        (
            "timeout 5m cargo build; timeout 1.5 curl x",
            &[
                ("timeout", Call),
                ("cargo", Call),
                (";", Sign),
                ("timeout", Call),
                ("curl", Call),
            ],
        ),
        (
            "echo 12$x 3'4' 5\\6",
            &[("echo", Call), ("$x", Number), ("'4'", Text)],
        ),
        (
            "((mask = 1 << (3+1))) && ls",
            &[
                ("((mask = 1 << (3+1)))", Number),
                ("&&", Sign),
                ("ls", Call),
            ],
        ),
        (
            "for ((i=0; i<3; i++)); do ls; done",
            &[
                ("for", Word),
                ("((i=0; i<3; i++))", Number),
                (";", Sign),
                ("do", Word),
                ("ls", Call),
                (";", Sign),
                ("done", Word),
            ],
        ),
        (
            "[[ a && b || c ]] && ls",
            &[
                ("[[", Call),
                ("&&", Sign),
                ("||", Sign),
                ("&&", Sign),
                ("ls", Call),
            ],
        ),
        (
            "[[ a && ( b || { ) ]] && ls",
            &[
                ("[[", Call),
                ("&&", Sign),
                ("(", Sign),
                ("||", Sign),
                (")", Sign),
                ("&&", Sign),
                ("ls", Call),
            ],
        ),
        (
            "a=(one { two } three); echo v\\=123",
            &[
                ("a", Number),
                ("=", Sign),
                ("(", Sign),
                (")", Sign),
                (";", Sign),
                ("echo", Call),
            ],
        ),
        (
            "cd /srv/shop && git status --short | head -20",
            &[
                ("cd", Call),
                ("&&", Sign),
                ("git", Call),
                ("--short", Flag),
                ("|", Sign),
                ("head", Call),
                ("-20", Flag),
            ],
        ),
        (
            r#"FOO=1 BAR="a b" cargo test --package=x -- --nocapture 2>&1"#,
            &[
                ("FOO", Number),
                ("=", Sign),
                ("1", Number),
                ("BAR", Number),
                ("=", Sign),
                ("\"a b\"", Text),
                ("cargo", Call),
                ("--package", Flag),
                ("--", Flag),
                ("--nocapture", Flag),
                ("2>&1", Sign),
            ],
        ),
        (
            r#"echo "$(git -C "$DIR" rev-parse HEAD)" '# no comment' # a comment"#,
            &[
                ("echo", Call),
                ("\"", Text),
                ("$(", Sign),
                ("git", Call),
                ("-C", Flag),
                ("\"", Text),
                ("$DIR", Number),
                ("\"", Text),
                (")", Sign),
                ("\"", Text),
                ("'# no comment'", Text),
                ("# a comment", Comment),
            ],
        ),
        (
            r#"for f in *.rs; do wc -l "$f"; done; if ! grep -q x y; then exit 1; fi"#,
            &[
                ("for", Word),
                ("in", Word),
                (";", Sign),
                ("do", Word),
                ("wc", Call),
                ("-l", Flag),
                ("\"", Text),
                ("$f", Number),
                ("\"", Text),
                (";", Sign),
                ("done", Word),
                (";", Sign),
                ("if", Word),
                ("!", Sign),
                ("grep", Call),
                ("-q", Flag),
                (";", Sign),
                ("then", Word),
                ("exit", Call),
                ("1", Number),
                (";", Sign),
                ("fi", Word),
            ],
        ),
        (
            "sudo systemctl restart shop; timeout 20 cargo build; FOO=$((1+2)) env A=b sh -c 'x'",
            &[
                ("sudo", Call),
                ("systemctl", Call),
                (";", Sign),
                ("timeout", Call),
                ("20", Number),
                ("cargo", Call),
                (";", Sign),
                ("FOO", Number),
                ("=", Sign),
                ("$((1+2))", Number),
                ("env", Call),
                ("A", Number),
                ("=", Sign),
                ("sh", Call),
                ("-c", Flag),
                ("'x'", Text),
            ],
        ),
        (
            r"find . -name '*.md' -exec rm {} \; ; echo $? ${HOME}/x $1",
            &[
                ("find", Call),
                ("-name", Flag),
                ("'*.md'", Text),
                ("-exec", Flag),
                (";", Sign),
                ("echo", Call),
                ("$?", Number),
                ("${HOME}", Number),
                ("$1", Number),
            ],
        ),
        (
            "export X=foo#bar Y=$@; nice -n 2 xargs -0 exec tool",
            &[
                ("export", Word),
                ("X", Number),
                ("=", Sign),
                ("Y", Number),
                ("=", Sign),
                ("$@", Number),
                (";", Sign),
                ("nice", Call),
                ("-n", Flag),
                ("2", Number),
                ("xargs", Call),
                ("-0", Flag),
                ("exec", Call),
                ("tool", Call),
            ],
        ),
        (
            "echo in if abc#abc || { ls & (true); }",
            &[
                ("echo", Call),
                ("||", Sign),
                ("{", Sign),
                ("ls", Call),
                ("&", Sign),
                ("(", Sign),
                ("true", Call),
                (")", Sign),
                (";", Sign),
                ("}", Sign),
            ],
        ),
        (
            "echo \"`ls -l`\"",
            &[
                ("echo", Call),
                ("\"", Text),
                ("`", Sign),
                ("ls", Call),
                ("-l", Flag),
                ("`", Sign),
                ("\"", Text),
            ],
        ),
    ];
    for (line, want) in cases {
        check(&mut Reader::new(Shell), line, want);
    }
}

#[test]
fn shell_across_lines() {
    let mut shell = Reader::new(Shell);
    check(
        &mut shell,
        "git commit -m \"$(cat <<'EOF'",
        &[
            ("git", Call),
            ("-m", Flag),
            ("\"", Text),
            ("$(", Sign),
            ("cat", Call),
            ("<<", Sign),
            ("'EOF'", Text),
        ],
    );
    check(&mut shell, "fix: it's not a command --here", &[]);
    check(&mut shell, "EOF", &[]);
    check(
        &mut shell,
        ")\" && git push",
        &[(")", Sign), ("\"", Text), ("&&", Sign), ("git", Call)],
    );
    check(&mut shell, "cargo build \\", &[("cargo", Call)]);
    check(&mut shell, "  --release", &[("--release", Flag)]);
    check(&mut shell, "ls", &[("ls", Call)]);
    check(
        &mut shell,
        "a=(x",
        &[("a", Number), ("=", Sign), ("(", Sign)],
    );
    check(&mut shell, " y z", &[]);
    check(&mut shell, ") echo", &[(")", Sign), ("echo", Call)]);
    check(
        &mut shell,
        "((mask = 1 << 3))",
        &[("((mask = 1 << 3))", Number)],
    );
    check(&mut shell, "ls", &[("ls", Call)]);
    for (open, close) in [("((", "))"), ("x=$((", "))"), ("echo \"$((", "))\"")] {
        shell.line(open);
        check(&mut shell, "  1 << (3", &[("  1 << (3", Number)]);
        check(&mut shell, "+ 1)", &[("+ 1)", Number)]);
        assert_eq!(shell.line(close)[0].range(), 0..2);
        check(&mut shell, "ls", &[("ls", Call)]);
    }
    check(
        &mut shell,
        "cat <<END | head -n $((",
        &[
            ("cat", Call),
            ("<<", Sign),
            ("END", Text),
            ("|", Sign),
            ("head", Call),
            ("-n", Flag),
            ("$((", Number),
        ],
    );
    check(&mut shell, "1 + 1", &[("1 + 1", Number)]);
    check(&mut shell, "))", &[("))", Number)]);
    check(&mut shell, "END (", &[]);
    check(&mut shell, "END", &[]);
    check(
        &mut shell,
        "x=$((",
        &[("x", Number), ("=", Sign), ("$((", Number)],
    );
    check(&mut shell, ")) ls", &[("))", Number), ("ls", Call)]);
    shell.line("echo \"$(( $(awk '");
    let line = "  END { print (NR }";
    check(&mut shell, line, &[(line, Number)]);
    check(
        &mut shell,
        ")' x) - 1 ))\"",
        &[(")' x) - 1 ))", Number), ("\"", Text)],
    );
    check(&mut shell, "ls", &[("ls", Call)]);
    for sum in [
        "((1 + $(printf '(' | wc -c)))",
        "((1 + $(printf \"\\\"(\" | wc -c)))",
        "((x[\"(\"] + 1))",
        "((${x#\\(} + 1))",
        "((x[')'] + 1))",
    ] {
        check(&mut shell, sum, &[(sum, Number)]);
        check(&mut shell, "ls", &[("ls", Call)]);
    }
    check(
        &mut shell,
        "[[ a =~ b*(#|#|$) ]] # c",
        &[
            ("[[", Call),
            ("(", Sign),
            ("|", Sign),
            ("|", Sign),
            (")", Sign),
            ("# c", Comment),
        ],
    );
    check(
        &mut shell,
        "a=(${b[@]+\"${b[@]}\"} ${c%\\}})",
        &[
            ("a", Number),
            ("=", Sign),
            ("(", Sign),
            ("${b[@]+\"${b[@]}\"}", Number),
            ("${c%\\}}", Number),
            (")", Sign),
        ],
    );
    check(&mut shell, "ls", &[("ls", Call)]);
    check(&mut shell, "[[ a &&", &[("[[", Call), ("&&", Sign)]);
    check(&mut shell, "b ]] || go", &[("||", Sign), ("go", Call)]);
    for (op, end) in [
        ("<<END", "END"),
        ("<<-END", "\tEND"),
        ("<<\"END\"", "END"),
        ("<<\\EOF", "EOF"),
        ("<<'END OF FILE'", "END OF FILE"),
        ("<<'END\"'", "END\""),
        ("<<E'N'D", "END"),
        ("<<E'ND\"'", "END\""),
        ("<<\"E \"\\'N", "E 'N"),
    ] {
        shell.line(&format!("cat {op}"));
        check(&mut shell, "x && f", &[]);
        check(&mut shell, end, &[]);
        check(&mut shell, "go", &[("go", Call)]);
    }
    shell.line("cat <<<END");
    check(&mut shell, "echo 'x", &[("echo", Call), ("'x", Text)]);
    check(&mut shell, "$a' \"y", &[("$a'", Text), ("\"y", Text)]);
    check(&mut shell, "$b\"", &[("$b", Number), ("\"", Text)]);
}

#[test]
fn every_cut_of_arbitrary_lines_is_safe_and_ranges_are_compact() {
    assert!(size_of::<Span>() <= 8);
    let mut seed = 17u32;
    let parts = [
        "'",
        "\"",
        "\\",
        "`",
        "$",
        "$(",
        "${",
        "$((",
        "{",
        "]",
        ")",
        "<",
        ">",
        "<<EOF",
        "<<-'界'",
        "EOF",
        "\u{0}",
        "!",
        "界",
        "é",
        "\u{2002}",
        "123",
        "a",
        " ",
        ";",
        "/*",
        "*/",
        "--",
        "::",
        "#",
        "=",
        ".",
        "|",
        "@",
        "((",
        "=(",
        "<script>",
        "</script>",
    ];
    let mut readers = [
        Plain, Shell, Rust, Js, Go, C, Python, Ruby, Sql, Lua, Data, Config, Markup, Css, Scss,
        Diff,
    ]
    .map(Reader::new);
    for _ in 0..120 {
        let mut text = String::new();
        for _ in 0..35 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            text.push_str(parts[seed as usize % parts.len()]);
        }
        for reader in &mut readers {
            *reader = Reader::new(reader.lang);
            for (n, _) in text.char_indices().rev() {
                let mut end = 0;
                for span in reader.line(&text[..n]) {
                    let r = span.range();
                    assert!(
                        end <= r.start && !r.is_empty() && text[..n].get(r.clone()).is_some(),
                        "{text:?} {n} {span:?}"
                    );
                    end = r.end;
                }
            }
        }
    }
    for mut reader in readers {
        assert!(reader.line(&"+".repeat(10241)).is_empty());
    }
    assert_eq!(Reader::new(Shell).line(&"$(".repeat(5000)).len(), 5000);
}
