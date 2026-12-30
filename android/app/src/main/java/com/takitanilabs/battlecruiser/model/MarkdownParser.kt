package com.takitanilabs.battlecruiser.model

import androidx.compose.runtime.Immutable
import java.net.URI

@Immutable
data class TextRun(
    val text: String,
    val bold: Boolean = false,
    val italic: Boolean = false,
    val strike: Boolean = false,
    val code: Boolean = false,
    val link: String? = null,
    val linkHost: String? = null,
)

enum class TableAlign { None, Left, Center, Right }

@Immutable
sealed interface MdBlock {
    val startOffset: Int

    @Immutable
    data class Paragraph(override val startOffset: Int, val runs: List<TextRun>) : MdBlock

    @Immutable
    data class Heading(override val startOffset: Int, val level: Int, val runs: List<TextRun>) : MdBlock

    @Immutable
    data class CodeBlock(override val startOffset: Int, val language: String, val text: String) : MdBlock

    @Immutable
    data class Quote(override val startOffset: Int, val blocks: List<MdBlock>) : MdBlock

    @Immutable
    data class ListBlock(
        override val startOffset: Int,
        val ordered: Boolean,
        val startNumber: Int,
        val items: List<ListItem>,
    ) : MdBlock

    @Immutable
    data class Table(
        override val startOffset: Int,
        val alignments: List<TableAlign>,
        val rows: List<List<List<TextRun>>>,
    ) : MdBlock

    @Immutable
    data class Rule(override val startOffset: Int) : MdBlock
}

@Immutable
data class ListItem(
    val taskChecked: Boolean? = null,
    val blocks: List<MdBlock>,
)

@Immutable
data class ParsedMarkdown(
    val source: String,
    val blocks: List<MdBlock>,
)

/**
 * Linear-time CommonMark + GFM (tables, strikethrough, task lists, autolinks, fenced code languages)
 * parser with incremental prefix reuse for lag-free live token streaming.
 */
object MarkdownParser {
    private val HEADING = Regex("""^ {0,3}(#{1,6})(?:[ \t]+(.*?))?[ \t]*#*[ \t]*$""")
    private val FENCE = Regex("""^( {0,3})(`{3,}|~{3,})(.*)$""")
    private val RULE = Regex("""^ {0,3}(?:(\*[ \t]*){3,}|(-[ \t]*){3,}|(_[ \t]*){3,})$""")
    private val UNORDERED = Regex("""^( {0,3})([-+*])(?:[ \t]+(.*)|$)""")
    private val ORDERED = Regex("""^( {0,3})(\d{1,9})([.)])(?:[ \t]+(.*)|$)""")
    private val TASK = Regex("""^\[([ xX])](?:[ \t]+(.*)|$)""")
    private val QUOTE = Regex("""^ {0,3}> ?(.*)$""")
    private val TABLE_SEP = Regex("""^\|?(?:[ \t]*:?-{1,}:?[ \t]*\|)+[ \t]*:?-{1,}:?[ \t]*\|?$""")
    private val URL_REGEX = Regex("""https?://[^\s<>`"]+""")
    private val LINK_DEF = Regex("""^ {0,3}\[([^\]]{1,200})]:[ \t]*<?(\S+?)>?(?:[ \t]+["'(].*["')])?[ \t]*$""")

    fun parseIncremental(previous: ParsedMarkdown?, source: String): ParsedMarkdown {
        if (previous != null && previous.source == source) return previous
        if (previous != null && source.startsWith(previous.source) && previous.blocks.size > 2 && !source.contains("]:")) {
            val keepCount = previous.blocks.size - 2
            val resumeOffset = previous.blocks[keepCount].startOffset
            if (resumeOffset in 1 until source.length) {
                val tailBlocks = parseBlocks(source.substring(resumeOffset), baseOffset = resumeOffset)
                return ParsedMarkdown(
                    source = source,
                    blocks = previous.blocks.subList(0, keepCount) + tailBlocks,
                )
            }
        }
        return ParsedMarkdown(source = source, blocks = parseBlocks(source, baseOffset = 0))
    }

    fun parse(source: String): List<MdBlock> = parseBlocks(source, baseOffset = 0)

    private fun parseBlocks(source: String, baseOffset: Int): List<MdBlock> {
        if (source.isEmpty()) return emptyList()
        val lines = ArrayList<Pair<Int, String>>()
        var pos = 0
        while (pos <= source.length) {
            val nl = source.indexOf('\n', pos)
            val end = if (nl < 0) source.length else nl
            val line = if (end > pos && source[end - 1] == '\r') {
                source.substring(pos, end - 1)
            } else {
                source.substring(pos, end)
            }
            lines.add((baseOffset + pos) to line)
            if (nl < 0) break
            pos = nl + 1
        }

        val refs = HashMap<String, String>()
        val filtered = ArrayList<Pair<Int, String>>(lines.size)
        for (entry in lines) {
            val m = LINK_DEF.matchEntire(entry.second)
            if (m != null) {
                val key = m.groupValues[1].trim().lowercase().replace(Regex("""\s+"""), " ")
                refs.putIfAbsent(key, m.groupValues[2])
            } else {
                filtered.add(entry)
            }
        }

        return parseLineRange(filtered, refs, depth = 0)
    }

    private fun parseLineRange(
        lines: List<Pair<Int, String>>,
        refs: Map<String, String>,
        depth: Int,
    ): List<MdBlock> {
        val out = ArrayList<MdBlock>()
        var i = 0
        while (i < lines.size) {
            val (offset, line) = lines[i]
            if (line.isBlank()) {
                i++
                continue
            }

            // Fenced code block
            val fence = FENCE.matchEntire(line)
            if (fence != null) {
                val marker = fence.groupValues[2]
                val fenceChar = marker[0]
                val fenceLen = marker.length
                val lang = fence.groupValues[3].trim().substringBefore(' ').substringBefore('\t')
                val codeLines = ArrayList<String>()
                i++
                while (i < lines.size) {
                    val cur = lines[i].second
                    val trimmed = cur.trim()
                    if (!cur.startsWith("    ") && trimmed.length >= fenceLen && trimmed.all { it == fenceChar }) {
                        i++
                        break
                    }
                    codeLines.add(cur)
                    i++
                }
                out.add(MdBlock.CodeBlock(offset, lang, codeLines.joinToString("\n")))
                continue
            }

            // ATX heading
            val heading = HEADING.matchEntire(line)
            if (heading != null) {
                val level = heading.groupValues[1].length
                val title = heading.groupValues[2].trim()
                out.add(MdBlock.Heading(offset, level, parseInline(title, refs)))
                i++
                continue
            }

            // Horizontal rule
            if (RULE.matches(line)) {
                out.add(MdBlock.Rule(offset))
                i++
                continue
            }

            // Blockquote
            val quote = QUOTE.matchEntire(line)
            if (quote != null && depth < 8) {
                val inner = ArrayList<Pair<Int, String>>()
                while (i < lines.size) {
                    val qm = QUOTE.matchEntire(lines[i].second) ?: break
                    inner.add(lines[i].first to qm.groupValues[1])
                    i++
                }
                out.add(MdBlock.Quote(offset, parseLineRange(inner, refs, depth + 1)))
                continue
            }

            // GFM Table
            if (i + 1 < lines.size && line.contains('|') && TABLE_SEP.matches(lines[i + 1].second.trim())) {
                val headerCells = splitTableRow(line)
                val sepCells = splitTableRow(lines[i + 1].second)
                if (headerCells.size == sepCells.size && headerCells.isNotEmpty()) {
                    val aligns = sepCells.map { cell ->
                        val t = cell.trim()
                        val left = t.startsWith(':')
                        val right = t.endsWith(':')
                        when {
                            left && right -> TableAlign.Center
                            right -> TableAlign.Right
                            left -> TableAlign.Left
                            else -> TableAlign.None
                        }
                    }
                    val rows = ArrayList<List<List<TextRun>>>()
                    rows.add(headerCells.map { parseInline(it, refs) })
                    i += 2
                    while (i < lines.size) {
                        val rowLine = lines[i].second
                        if (rowLine.isBlank() || !rowLine.contains('|')) break
                        val cells = splitTableRow(rowLine)
                        val padded = List(aligns.size) { idx -> parseInline(cells.getOrElse(idx) { "" }, refs) }
                        rows.add(padded)
                        i++
                    }
                    out.add(MdBlock.Table(offset, aligns, rows))
                    continue
                }
            }

            // Unordered or Ordered List
            val uMatch = UNORDERED.matchEntire(line)
            val oMatch = if (uMatch == null) ORDERED.matchEntire(line) else null
            if ((uMatch != null || oMatch != null) && depth < 8) {
                val ordered = oMatch != null
                val startNum = oMatch?.groupValues?.get(2)?.toIntOrNull() ?: 1
                val listItems = ArrayList<ListItem>()
                while (i < lines.size) {
                    val curLine = lines[i].second
                    val curMatch = if (ordered) ORDERED.matchEntire(curLine) else UNORDERED.matchEntire(curLine)
                    if (curMatch == null) break
                    val itemStart = lines[i].first
                    var firstText = if (ordered) curMatch.groupValues[4] else curMatch.groupValues[3]
                    var taskChecked: Boolean? = null
                    val tm = TASK.matchEntire(firstText.trimStart())
                    if (tm != null) {
                        taskChecked = tm.groupValues[1].equals("x", ignoreCase = true)
                        firstText = tm.groupValues[2]
                    }
                    val itemLines = ArrayList<Pair<Int, String>>()
                    itemLines.add(itemStart to firstText)
                    i++
                    while (i < lines.size) {
                        val nextLine = lines[i].second
                        if (nextLine.isBlank()) break
                        if (UNORDERED.matches(nextLine) || ORDERED.matches(nextLine) || FENCE.matches(nextLine) || HEADING.matches(nextLine)) {
                            break
                        }
                        if (nextLine.startsWith("  ") || nextLine.startsWith("\t")) {
                            itemLines.add(lines[i].first to nextLine.trimStart())
                            i++
                        } else {
                            itemLines.add(lines[i].first to nextLine)
                            i++
                        }
                    }
                    val subBlocks = parseLineRange(itemLines, refs, depth + 1)
                    listItems.add(ListItem(taskChecked = taskChecked, blocks = subBlocks))
                }
                out.add(MdBlock.ListBlock(offset, ordered, startNum, listItems))
                continue
            }

            // Paragraph (with setext heading check)
            val paraLines = ArrayList<String>()
            paraLines.add(line.trimStart())
            i++
            var setextLevel: Int? = null
            while (i < lines.size) {
                val cur = lines[i].second
                if (cur.isBlank()) break
                if (paraLines.size == 1 && cur.trim().let { t -> t.length >= 2 && (t.all { it == '=' } || t.all { it == '-' }) }) {
                    setextLevel = if (cur.trim()[0] == '=') 1 else 2
                    i++
                    break
                }
                if (FENCE.matches(cur) || HEADING.matches(cur) || RULE.matches(cur) || QUOTE.matches(cur) ||
                    UNORDERED.matches(cur) || ORDERED.matches(cur)
                ) {
                    break
                }
                if (i + 1 < lines.size && cur.contains('|') && TABLE_SEP.matches(lines[i + 1].second.trim())) {
                    break
                }
                paraLines.add(cur.trimStart())
                i++
            }
            val joined = paraLines.joinToString("\n").trimEnd()
            if (setextLevel != null) {
                out.add(MdBlock.Heading(offset, setextLevel, parseInline(joined, refs)))
            } else {
                out.add(MdBlock.Paragraph(offset, parseInline(joined, refs)))
            }
        }
        return out
    }

    private fun splitTableRow(line: String): List<String> {
        val trimmed = line.trim().removePrefix("|").removeSuffix("|")
        val out = ArrayList<String>()
        val cur = StringBuilder()
        var i = 0
        while (i < trimmed.length) {
            val c = trimmed[i]
            if (c == '\\' && i + 1 < trimmed.length && trimmed[i + 1] == '|') {
                cur.append('|')
                i += 2
            } else if (c == '|') {
                out.add(cur.toString().trim())
                cur.setLength(0)
                i++
            } else {
                cur.append(c)
                i++
            }
        }
        out.add(cur.toString().trim())
        return out
    }

    fun parseInline(text: String, refs: Map<String, String> = emptyMap()): List<TextRun> {
        if (text.isEmpty()) return emptyList()
        val raw = ArrayList<TextRun>()
        parseSpan(text, 0, text.length, refs, bold = false, italic = false, strike = false, link = null, out = raw)
        return expandAutolinks(mergeAdjacent(raw))
    }

    private fun parseSpan(
        s: String,
        from: Int,
        to: Int,
        refs: Map<String, String>,
        bold: Boolean,
        italic: Boolean,
        strike: Boolean,
        link: String?,
        out: MutableList<TextRun>,
    ) {
        val buf = StringBuilder()
        fun flush() {
            if (buf.isNotEmpty()) {
                out.add(TextRun(buf.toString(), bold = bold, italic = italic, strike = strike, link = link))
                buf.setLength(0)
            }
        }
        var i = from
        while (i < to) {
            val c = s[i]
            // Backslash escape
            if (c == '\\' && i + 1 < to && s[i + 1] in "!\"#\$%&'()*+,-./:;<=>?@[\\]^_`{|}~") {
                buf.append(s[i + 1])
                i += 2
                continue
            }
            // Inline code span
            if (c == '`') {
                var ticks = 0
                while (i + ticks < to && s[i + ticks] == '`') ticks++
                val close = findClosingTicks(s, i + ticks, to, ticks)
                if (close >= 0) {
                    flush()
                    var code = s.substring(i + ticks, close).replace('\n', ' ')
                    if (code.length >= 2 && code.startsWith(' ') && code.endsWith(' ') && code.isNotBlank()) {
                        code = code.substring(1, code.length - 1)
                    }
                    out.add(TextRun(code, bold = bold, italic = italic, strike = strike, code = true, link = link))
                    i = close + ticks
                    continue
                }
                buf.append(s, i, i + ticks)
                i += ticks
                continue
            }
            // Links: [label](url) or [label][ref]
            if (c == '[' && link == null) {
                val closeBracket = findMatchingBracket(s, i, to)
                if (closeBracket > i) {
                    val labelStart = i + 1
                    var resolvedUrl: String? = null
                    var nextPos = -1
                    if (closeBracket + 1 < to && s[closeBracket + 1] == '(') {
                        val closeParen = findMatchingParen(s, closeBracket + 1, to)
                        if (closeParen > closeBracket + 1) {
                            val rawTarget = s.substring(closeBracket + 2, closeParen).trim()
                                .removePrefix("<").substringBefore('>').substringBefore(' ')
                            resolvedUrl = sanitizeUrl(rawTarget)
                            nextPos = closeParen + 1
                        }
                    } else if (refs.isNotEmpty()) {
                        val refKey = s.substring(labelStart, closeBracket).trim().lowercase().replace(Regex("""\s+"""), " ")
                        val refUrl = refs[refKey]?.let { sanitizeUrl(it) }
                        if (refUrl != null) {
                            resolvedUrl = refUrl
                            nextPos = if (closeBracket + 2 < to && s[closeBracket + 1] == '[' && s[closeBracket + 2] == ']') {
                                closeBracket + 3
                            } else {
                                closeBracket + 1
                            }
                        }
                    }
                    if (resolvedUrl != null && nextPos > 0) {
                        flush()
                        parseSpan(s, labelStart, closeBracket, refs, bold, italic, strike, resolvedUrl, out)
                        i = nextPos
                        continue
                    }
                }
            }
            // Angle autolink <https://...>
            if (c == '<' && link == null) {
                val closeAngle = s.indexOf('>', i + 1)
                if (closeAngle in (i + 2) until to) {
                    val candidate = s.substring(i + 1, closeAngle)
                    val safe = sanitizeUrl(candidate)
                    if (safe != null) {
                        flush()
                        out.add(TextRun(candidate, bold = bold, italic = italic, strike = strike, link = safe))
                        i = closeAngle + 1
                        continue
                    }
                }
            }
            // Bold (** or __)
            if ((c == '*' || c == '_') && i + 1 < to && s[i + 1] == c && !bold) {
                val marker = if (c == '*') "**" else "__"
                val close = findDelimiter(s, i + 2, to, marker)
                if (close > i + 2) {
                    flush()
                    parseSpan(s, i + 2, close, refs, bold = true, italic = italic, strike = strike, link = link, out = out)
                    i = close + 2
                    continue
                }
            }
            // Strikethrough (~~)
            if (c == '~' && i + 1 < to && s[i + 1] == '~' && !strike) {
                val close = findDelimiter(s, i + 2, to, "~~")
                if (close > i + 2) {
                    flush()
                    parseSpan(s, i + 2, close, refs, bold = bold, italic = italic, strike = true, link = link, out = out)
                    i = close + 2
                    continue
                }
            }
            // Italic (* or _ not mid-word)
            if ((c == '*' || c == '_') && !italic) {
                val okOpen = c == '*' || i == from || !s[i - 1].isLetterOrDigit()
                if (okOpen && i + 1 < to && !s[i + 1].isWhitespace()) {
                    val close = findSingleDelimiter(s, i + 1, to, c)
                    if (close > i + 1) {
                        flush()
                        parseSpan(s, i + 1, close, refs, bold = bold, italic = true, strike = strike, link = link, out = out)
                        i = close + 1
                        continue
                    }
                }
            }
            buf.append(c)
            i++
        }
        flush()
    }

    private fun findClosingTicks(s: String, from: Int, to: Int, count: Int): Int {
        var i = from
        while (i < to) {
            if (s[i] == '`') {
                var n = 0
                while (i + n < to && s[i + n] == '`') n++
                if (n == count) return i
                i += n
            } else {
                i++
            }
        }
        return -1
    }

    private fun findMatchingBracket(s: String, openIdx: Int, to: Int): Int {
        var depth = 0
        var i = openIdx
        while (i < to) {
            when (s[i]) {
                '\\' -> i++
                '[' -> depth++
                ']' -> if (--depth == 0) return i
            }
            i++
        }
        return -1
    }

    private fun findMatchingParen(s: String, openIdx: Int, to: Int): Int {
        var depth = 0
        var i = openIdx
        while (i < to) {
            when (s[i]) {
                '\\' -> i++
                '(' -> depth++
                ')' -> if (--depth == 0) return i
            }
            i++
        }
        return -1
    }

    private fun findDelimiter(s: String, from: Int, to: Int, marker: String): Int {
        var i = from
        while (i + marker.length <= to) {
            if (s[i] == '\\') {
                i += 2
                continue
            }
            if (s[i] == '`') {
                var ticks = 0
                while (i + ticks < to && s[i + ticks] == '`') ticks++
                val close = findClosingTicks(s, i + ticks, to, ticks)
                i = if (close >= 0) close + ticks else i + ticks
                continue
            }
            if (s.regionMatches(i, marker, 0, marker.length) && !s[i - 1].isWhitespace()) {
                return i
            }
            i++
        }
        return -1
    }

    private fun findSingleDelimiter(s: String, from: Int, to: Int, ch: Char): Int {
        var i = from
        while (i < to) {
            if (s[i] == '\\') {
                i += 2
                continue
            }
            if (s[i] == '`') {
                var ticks = 0
                while (i + ticks < to && s[i + ticks] == '`') ticks++
                val close = findClosingTicks(s, i + ticks, to, ticks)
                i = if (close >= 0) close + ticks else i + ticks
                continue
            }
            if (s[i] == ch && (i + 1 >= to || s[i + 1] != ch) && !s[i - 1].isWhitespace()) {
                val okClose = ch == '*' || i + 1 >= to || !s[i + 1].isLetterOrDigit()
                if (okClose) return i
            }
            i++
        }
        return -1
    }

    private fun sanitizeUrl(url: String): String? {
        if (url.length >= 2000) return null
        val lower = url.lowercase()
        if (!lower.startsWith("https://") && !lower.startsWith("http://") && !lower.startsWith("mailto:")) {
            return null
        }
        return url
    }

    private fun hostHint(text: String, url: String): String? {
        if (!url.startsWith("http://", ignoreCase = true) && !url.startsWith("https://", ignoreCase = true)) {
            return null
        }
        val host = runCatching { URI(url).host }.getOrNull()?.takeIf { it.isNotBlank() } ?: return null
        val textHost = text.split(Regex("""[/?#]+""")).getOrNull(1)
        return if (text == url && textHost == host) null else host
    }

    private fun mergeAdjacent(runs: List<TextRun>): List<TextRun> {
        if (runs.size <= 1) return runs
        val out = ArrayList<TextRun>(runs.size)
        for (run in runs) {
            val prev = out.lastOrNull()
            if (prev != null && !prev.code && !run.code &&
                prev.bold == run.bold && prev.italic == run.italic &&
                prev.strike == run.strike && prev.link == run.link
            ) {
                out[out.lastIndex] = prev.copy(text = prev.text + run.text)
            } else {
                out.add(run)
            }
        }
        return out
    }

    private fun expandAutolinks(runs: List<TextRun>): List<TextRun> {
        val out = ArrayList<TextRun>(runs.size)
        for (run in runs) {
            if (run.link != null) {
                out.add(run.copy(linkHost = hostHint(run.text, run.link)))
                continue
            }
            if (run.code || !run.text.contains("://")) {
                out.add(run)
                continue
            }
            var pos = 0
            for (m in URL_REGEX.findAll(run.text)) {
                var end = m.range.last + 1
                while (end > m.range.first && run.text[end - 1] in ".,;:!?'") end--
                while (end > m.range.first && run.text[end - 1] == ')' &&
                    run.text.substring(m.range.first, end).count { it == ')' } >
                    run.text.substring(m.range.first, end).count { it == '(' }
                ) {
                    end--
                }
                val url = run.text.substring(m.range.first, end)
                if (url.endsWith("://")) continue
                if (m.range.first > pos) {
                    out.add(run.copy(text = run.text.substring(pos, m.range.first)))
                }
                out.add(run.copy(text = url, link = url, linkHost = hostHint(url, url)))
                pos = end
            }
            if (pos < run.text.length) {
                out.add(run.copy(text = run.text.substring(pos)))
            }
        }
        return out
    }
}
