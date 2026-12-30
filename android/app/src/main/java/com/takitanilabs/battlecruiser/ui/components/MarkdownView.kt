package com.takitanilabs.battlecruiser.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.model.CodeHighlighter
import com.takitanilabs.battlecruiser.model.MarkdownParser
import com.takitanilabs.battlecruiser.model.MdBlock
import com.takitanilabs.battlecruiser.model.ParsedMarkdown
import com.takitanilabs.battlecruiser.model.TableAlign
import com.takitanilabs.battlecruiser.model.TextRun
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserPalette
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.InterFontFamily
import com.takitanilabs.battlecruiser.ui.theme.JetBrainsMonoFontFamily
import kotlinx.coroutines.delay

@Composable
fun MarkdownView(
    text: String,
    modifier: Modifier = Modifier,
    muted: Boolean = false,
    highlightQuery: String = "",
) {
    val palette = BattlecruiserTheme.palette
    val proseSp = BattlecruiserTheme.proseSp
    val parsedHolder = remember { mutableStateOf<ParsedMarkdown?>(null) }
    val parsed = remember(text) {
        MarkdownParser.parseIncremental(parsedHolder.value, text).also {
            parsedHolder.value = it
        }
    }

    SelectionContainer(modifier = modifier) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (block in parsed.blocks) {
                MarkdownBlockView(
                    block = block,
                    palette = palette,
                    proseSp = proseSp,
                    baseColor = if (muted) palette.text2 else palette.text,
                    highlightQuery = highlightQuery,
                )
            }
        }
    }
}

@Composable
private fun MarkdownBlockView(
    block: MdBlock,
    palette: BattlecruiserPalette,
    proseSp: Int,
    baseColor: Color,
    highlightQuery: String,
) {
    when (block) {
        is MdBlock.Paragraph -> {
            RunsText(
                runs = block.runs,
                palette = palette,
                style = TextStyle(
                    fontFamily = InterFontFamily,
                    fontSize = proseSp.sp,
                    lineHeight = (proseSp * 1.52f).sp,
                    color = baseColor,
                ),
                isHeading = false,
                highlightQuery = highlightQuery,
            )
        }
        is MdBlock.Heading -> {
            val sizeSp = when (block.level) {
                1 -> (proseSp + 5).sp
                2 -> (proseSp + 3).sp
                3 -> (proseSp + 1).sp
                else -> proseSp.sp
            }
            Spacer(Modifier.height(2.dp))
            RunsText(
                runs = block.runs,
                palette = palette,
                style = TextStyle(
                    fontFamily = InterFontFamily,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = sizeSp,
                    lineHeight = (sizeSp.value * 1.32f).sp,
                    color = palette.title,
                ),
                isHeading = true,
                highlightQuery = highlightQuery,
            )
        }
        is MdBlock.CodeBlock -> {
            CodeBlockCard(
                code = block.text,
                language = block.language,
                palette = palette,
                proseSp = proseSp,
            )
        }
        is MdBlock.Quote -> {
            val edge = palette.edge
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .drawBehind {
                        drawLine(
                            color = edge,
                            start = Offset(1.dp.toPx(), 2.dp.toPx()),
                            end = Offset(1.dp.toPx(), size.height - 2.dp.toPx()),
                            strokeWidth = 2.dp.toPx(),
                        )
                    }
                    .padding(start = 12.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                for (inner in block.blocks) {
                    MarkdownBlockView(
                        block = inner,
                        palette = palette,
                        proseSp = proseSp,
                        baseColor = palette.text2,
                        highlightQuery = highlightQuery,
                    )
                }
            }
        }
        is MdBlock.ListBlock -> {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                block.items.forEachIndexed { idx, item ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.Top,
                    ) {
                        val marker = when {
                            item.taskChecked == true -> "\u2611"
                            item.taskChecked == false -> "\u2610"
                            block.ordered -> "${block.startNumber + idx}."
                            else -> "\u2022"
                        }
                        Text(
                            text = marker,
                            color = palette.point,
                            fontFamily = InterFontFamily,
                            fontWeight = FontWeight.Medium,
                            fontSize = proseSp.sp,
                            lineHeight = (proseSp * 1.52f).sp,
                            modifier = Modifier.padding(end = 8.dp),
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            for (sub in item.blocks) {
                                MarkdownBlockView(
                                    block = sub,
                                    palette = palette,
                                    proseSp = proseSp,
                                    baseColor = baseColor,
                                    highlightQuery = highlightQuery,
                                )
                            }
                        }
                    }
                }
            }
        }
        is MdBlock.Table -> {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
            ) {
                Column(
                    modifier = Modifier
                        .clip(RoundedCornerShape(8.dp))
                        .border(1.dp, palette.line, RoundedCornerShape(8.dp)),
                ) {
                    block.rows.forEachIndexed { rowIdx, cells ->
                        if (rowIdx > 0) HorizontalDivider(color = palette.line, thickness = 1.dp)
                        Row(
                            modifier = Modifier.background(if (rowIdx == 0) palette.well else Color.Transparent),
                        ) {
                            cells.forEachIndexed { colIdx, cellRuns ->
                                val align = when (block.alignments.getOrNull(colIdx)) {
                                    TableAlign.Right -> TextAlign.End
                                    TableAlign.Center -> TextAlign.Center
                                    else -> TextAlign.Start
                                }
                                Box(
                                    modifier = Modifier
                                        .padding(horizontal = 10.dp, vertical = 6.dp),
                                ) {
                                    RunsText(
                                        runs = cellRuns,
                                        palette = palette,
                                        style = TextStyle(
                                            fontFamily = InterFontFamily,
                                            fontWeight = if (rowIdx == 0) FontWeight.SemiBold else FontWeight.Normal,
                                            fontSize = (proseSp - 1).coerceAtLeast(12).sp,
                                            lineHeight = (proseSp * 1.4f).sp,
                                            color = baseColor,
                                            textAlign = align,
                                        ),
                                        isHeading = false,
                                        highlightQuery = highlightQuery,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
        is MdBlock.Rule -> {
            HorizontalDivider(
                color = palette.line,
                thickness = 1.dp,
                modifier = Modifier.padding(vertical = 4.dp),
            )
        }
    }
}

@Composable
private fun CodeBlockCard(
    code: String,
    language: String,
    palette: BattlecruiserPalette,
    proseSp: Int,
) {
    @Suppress("DEPRECATION")
    val clipboard = LocalClipboardManager.current
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1500L)
            copied = false
        }
    }
    val highlighted = remember(code, language, palette) {
        CodeHighlighter.highlightCode(code, language, palette)
    }
    val codeSp = (proseSp - 2).coerceAtLeast(11)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(palette.well)
            .border(1.dp, palette.line, RoundedCornerShape(8.dp)),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 10.dp, end = 4.dp, top = 2.dp, bottom = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = language.ifBlank { "code" },
                fontFamily = JetBrainsMonoFontFamily,
                fontSize = 11.sp,
                color = palette.text3,
            )
            Row(
                modifier = Modifier
                    .clip(RoundedCornerShape(6.dp))
                    .clickable(role = Role.Button) {
                        clipboard.setText(AnnotatedString(code))
                        copied = true
                    }
                    .padding(horizontal = 8.dp, vertical = 6.dp)
                    .semantics { contentDescription = "Copy code" },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Icon(
                    imageVector = if (copied) Icons.Rounded.Check else Icons.Rounded.ContentCopy,
                    contentDescription = null,
                    tint = if (copied) palette.done else palette.text3,
                    modifier = Modifier.size(14.dp),
                )
                Text(
                    text = if (copied) "Copied" else "Copy",
                    fontSize = 12.sp,
                    color = if (copied) palette.done else palette.text3,
                )
            }
        }
        HorizontalDivider(color = palette.line, thickness = 1.dp)
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 10.dp, vertical = 8.dp),
        ) {
            Text(
                text = highlighted,
                style = TextStyle(
                    fontFamily = JetBrainsMonoFontFamily,
                    fontSize = codeSp.sp,
                    lineHeight = (codeSp * 1.48f).sp,
                    color = palette.text,
                ),
            )
        }
    }
}

@Composable
private fun RunsText(
    runs: List<TextRun>,
    palette: BattlecruiserPalette,
    style: TextStyle,
    isHeading: Boolean,
    highlightQuery: String,
) {
    val uriHandler = LocalUriHandler.current
    val annotated = remember(runs, palette, isHeading, highlightQuery, style.fontSize) {
        buildAnnotatedString {
            for (run in runs) {
                val start = length
                val textColor = when {
                    run.link != null -> palette.link
                    run.code -> palette.name
                    run.bold && !isHeading -> palette.strong
                    else -> Color.Unspecified
                }
                val span = SpanStyle(
                    color = textColor,
                    fontWeight = if (run.bold) FontWeight.SemiBold else null,
                    fontStyle = if (run.italic) FontStyle.Italic else null,
                    textDecoration = when {
                        run.strike && run.link != null -> TextDecoration.combine(
                            listOf(TextDecoration.LineThrough, TextDecoration.Underline),
                        )
                        run.strike -> TextDecoration.LineThrough
                        run.link != null -> TextDecoration.Underline
                        else -> null
                    },
                    fontFamily = if (run.code) JetBrainsMonoFontFamily else null,
                    fontSize = if (run.code) (style.fontSize.value * 0.9f).sp else style.fontSize,
                    background = if (run.code) palette.well else Color.Unspecified,
                )

                if (run.link != null) {
                    pushLink(
                        LinkAnnotation.Url(
                            url = run.link,
                            styles = TextLinkStyles(style = span),
                            linkInteractionListener = {
                                runCatching { uriHandler.openUri(run.link) }
                            },
                        ),
                    )
                    append(run.text)
                    pop()
                    if (!run.linkHost.isNullOrBlank()) {
                        pushStyle(SpanStyle(color = palette.text3, fontSize = 12.sp))
                        append(" ${run.linkHost}")
                        pop()
                    }
                } else {
                    append(run.text)
                    addStyle(span, start, length)
                }
            }
            if (highlightQuery.isNotBlank()) {
                val full = toString()
                val lower = full.lowercase()
                val needle = highlightQuery.trim().lowercase()
                if (needle.isNotEmpty()) {
                    var at = 0
                    while (at < lower.length) {
                        val found = lower.indexOf(needle, at)
                        if (found < 0) break
                        addStyle(
                            SpanStyle(background = palette.found, color = palette.text),
                            found,
                            found + needle.length,
                        )
                        at = found + needle.length
                    }
                }
            }
        }
    }
    Text(text = annotated, style = style)
}
