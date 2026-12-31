package com.takitanilabs.battlecruiser.model

import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserPalette

/**
 * Lightweight, zero-dependency syntax tokenizer mirroring Battlecruiser desktop's `crates/bc-ui/src/code.rs`
 * color roles: comments (`text3`), strings (`name`), keywords (`title`), numbers (`strong`),
 * calls (`link`), types (`sort`), flags/options (`option`), operators/punctuation (`point`), diff (`add`/`del`).
 */
object CodeHighlighter {
    private val KEYWORDS = setOf(
        "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "for", "while", "loop", "if", "else",
        "match", "return", "break", "continue", "use", "mod", "crate", "where", "async", "await", "move",
        "const", "static", "type", "unsafe", "extern", "ref", "in", "as", "self", "Self", "super", "true", "false",
        "fun", "val", "var", "class", "object", "interface", "data", "sealed", "override", "private", "internal",
        "protected", "open", "companion", "when", "try", "catch", "finally", "throw", "package", "import", "null",
        "def", "lambda", "from", "with", "yield", "pass", "raise", "except", "None", "True", "False", "and", "or", "not",
        "function", "export", "default", "switch", "case", "new", "typeof", "instanceof", "undefined", "void",
        "func", "defer", "go", "chan", "select", "range", "map", "nil", "SELECT", "FROM", "WHERE", "INSERT",
        "INTO", "UPDATE", "DELETE", "CREATE", "TABLE", "INDEX", "ORDER", "BY", "GROUP", "LIMIT", "JOIN", "ON",
        "SET", "VALUES", "AND", "OR", "NOT", "NULL", "AS", "LEFT", "INNER", "DISTINCT", "CASE", "WHEN", "THEN", "END",
    )

    private val SHELL_LANGS = setOf("sh", "bash", "zsh", "shell", "cmd")

    fun highlightCode(code: String, language: String, palette: BattlecruiserPalette): AnnotatedString {
        if (code.length > 64_000) return AnnotatedString(code)
        val lang = language.lowercase()
        if (lang == "diff" || lang == "patch") return highlightDiff(code, palette)
        val isShell = lang in SHELL_LANGS
        val hashComments = isShell || lang in setOf("py", "python", "rb", "ruby", "yaml", "yml", "toml", "ini")
        val dashComments = lang == "sql"

        return buildAnnotatedString {
            append(code)
            val len = code.length
            var i = 0
            while (i < len) {
                val c = code[i]
                // Line comment // or # or --
                if ((c == '/' && i + 1 < len && code[i + 1] == '/') ||
                    (hashComments && c == '#') ||
                    (dashComments && c == '-' && i + 1 < len && code[i + 1] == '-')
                ) {
                    val end = code.indexOf('\n', i).let { if (it < 0) len else it }
                    addStyle(SpanStyle(color = palette.text3), i, end)
                    i = end
                    continue
                }
                // Block comment /* ... */
                if (c == '/' && i + 1 < len && code[i + 1] == '*') {
                    val end = code.indexOf("*/", i + 2).let { if (it < 0) len else it + 2 }
                    addStyle(SpanStyle(color = palette.text3), i, end)
                    i = end
                    continue
                }
                // Strings "..." or '...' or `...`
                if (c == '"' || c == '\'' || c == '`') {
                    // Rust lifetime like 'a shouldn't swallow the whole line
                    if (c == '\'' && (lang == "rs" || lang == "rust") &&
                        i + 2 < len && code[i + 2] != '\'' && code[i + 1] != '\\'
                    ) {
                        var end = i + 1
                        while (end < len && (code[end].isLetterOrDigit() || code[end] == '_')) end++
                        addStyle(SpanStyle(color = palette.option), i, end)
                        i = end
                        continue
                    }
                    var end = i + 1
                    while (end < len) {
                        val sc = code[end]
                        if (sc == '\\' && end + 1 < len) {
                            end += 2
                            continue
                        }
                        if (sc == c) {
                            end++
                            break
                        }
                        if (sc == '\n' && c != '`') break
                        end++
                    }
                    addStyle(SpanStyle(color = palette.name), i, end)
                    i = end
                    continue
                }
                // CLI option flags (-f, --flag)
                if (isShell && c == '-' && (i == 0 || code[i - 1].isWhitespace()) &&
                    i + 1 < len && (code[i + 1].isLetter() || code[i + 1] == '-')
                ) {
                    var end = i + 1
                    while (end < len && (code[end].isLetterOrDigit() || code[end] == '-' || code[end] == '_')) end++
                    addStyle(SpanStyle(color = palette.option), i, end)
                    i = end
                    continue
                }
                // Shell env vars ($VAR, ${VAR})
                if (isShell && c == '$' && i + 1 < len && (code[i + 1].isLetter() || code[i + 1] == '_' || code[i + 1] == '{')) {
                    var end = i + 1
                    if (code[end] == '{') {
                        val close = code.indexOf('}', end + 1)
                        end = if (close >= 0) close + 1 else len
                    } else {
                        while (end < len && (code[end].isLetterOrDigit() || code[end] == '_')) end++
                    }
                    addStyle(SpanStyle(color = palette.strong), i, end)
                    i = end
                    continue
                }
                // Numbers
                if (c.isDigit() && (i == 0 || (!code[i - 1].isLetterOrDigit() && code[i - 1] != '_'))) {
                    var end = i + 1
                    while (end < len && (code[end].isLetterOrDigit() || code[end] == '.' || code[end] == '_')) end++
                    addStyle(SpanStyle(color = palette.strong), i, end)
                    i = end
                    continue
                }
                // Identifiers / keywords / types / calls
                if (c.isLetter() || c == '_') {
                    var end = i + 1
                    while (end < len && (code[end].isLetterOrDigit() || code[end] == '_')) end++
                    val word = code.substring(i, end)
                    val color = when {
                        word in KEYWORDS -> palette.title
                        end < len && code[end] == '(' -> palette.link
                        word[0].isUpperCase() && word.any { it.isLowerCase() } -> palette.sort
                        word.length > 1 && word.all { it.isUpperCase() || it == '_' || it.isDigit() } -> palette.strong
                        else -> null
                    }
                    if (color != null) addStyle(SpanStyle(color = color), i, end)
                    i = end
                    continue
                }
                // Annotations / attributes (@Foo, #[foo])
                if (c == '@' && i + 1 < len && code[i + 1].isLetter()) {
                    var end = i + 1
                    while (end < len && (code[end].isLetterOrDigit() || code[end] == '_')) end++
                    addStyle(SpanStyle(color = palette.sort), i, end)
                    i = end
                    continue
                }
                i++
            }
        }
    }

    fun highlightDiff(diffText: String, palette: BattlecruiserPalette): AnnotatedString = buildAnnotatedString {
        val lines = diffText.split('\n')
        for ((index, rawLine) in lines.withIndex()) {
            val line = if (rawLine == "@@") "\u2026" else rawLine
            val start = length
            append(line)
            if (index < lines.lastIndex) append('\n')
            val end = length
            val style = when {
                rawLine.startsWith("+++") || rawLine.startsWith("---") -> SpanStyle(color = palette.text2)
                rawLine.startsWith("+") -> SpanStyle(color = palette.add, background = palette.addGround)
                rawLine.startsWith("-") -> SpanStyle(color = palette.del, background = palette.delGround)
                rawLine.startsWith("@@") -> SpanStyle(color = palette.text3)
                else -> null
            }
            if (style != null) addStyle(style, start, end)
        }
    }
}
