package com.takitanilabs.battlecruiser.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.WarningAmber
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.BattlecruiserController
import com.takitanilabs.battlecruiser.BodyEntry
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.audio.VoicePhase
import com.takitanilabs.battlecruiser.model.CodeHighlighter
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.model.RowsBuilder
import com.takitanilabs.battlecruiser.model.TranscriptRow
import com.takitanilabs.battlecruiser.proto.Content
import com.takitanilabs.battlecruiser.proto.Part
import com.takitanilabs.battlecruiser.proto.PartFormat
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.ui.components.AskCard
import com.takitanilabs.battlecruiser.ui.components.MarkdownView
import com.takitanilabs.battlecruiser.ui.components.PictureThumb
import com.takitanilabs.battlecruiser.ui.components.StatusMark
import com.takitanilabs.battlecruiser.ui.components.Touch
import com.takitanilabs.battlecruiser.ui.components.colorForMark
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.JetBrainsMonoFontFamily
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch

/**
 * The transcript of one conversation with what belongs to its end: the state, a question, replies and the composer. It
 * is made new for every conversation, so nothing that is typed or found in one can end up in another.
 */
@Composable
fun ConversationBody(
    state: UiState,
    thread: ThreadInfo?,
    controller: BattlecruiserController,
    find: FindState,
    /** The window is low and a question waits, so only what it takes to answer stays. */
    low: Boolean,
    onPicture: (Picture) -> Unit,
    notice: @Composable () -> Unit,
    modifier: Modifier = Modifier,
) {
    val palette = BattlecruiserTheme.palette
    val haptics = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val id = state.selectedThreadId ?: return
    val transcript = state.transcript
    val agentName = remember(state.accounts, thread?.config?.account) {
        Formatter.agentName(state.accounts, thread?.config?.account)
    }

    // Tick at 1Hz ONLY while a turn is running or microphone is actively listening; idle paints nothing.
    val hasRunningTimer = remember(transcript, state.voice, id) {
        val lastTurnOpen = transcript?.page?.turns?.lastOrNull()?.end == null &&
            transcript?.page?.turns?.isNotEmpty() == true
        val voiceListening = state.voice.threadId == id && state.voice.phase == VoicePhase.Listening
        lastTurnOpen || voiceListening
    }
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(hasRunningTimer) {
        if (!hasRunningTimer) return@LaunchedEffect
        while (true) {
            delay(1_000L)
            now = System.currentTimeMillis()
        }
    }

    // A long transcript takes longer than a frame. The header and the tabs answer the tap first.
    var ready by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        withFrameNanos {}
        ready = true
    }
    val rows = remember(transcript.takeIf { ready }, state.accounts, state.openKeys, state.waitingSends, now) {
        if (transcript == null || !ready) {
            emptyList()
        } else {
            RowsBuilder.build(
                transcript = transcript,
                accounts = state.accounts,
                openKeys = state.openKeys,
                waitingLocal = state.waitingSends,
                now = now,
            )
        }
    }
    val statusBanner = remember(transcript, agentName, now) {
        transcript?.let { RowsBuilder.statusBanner(it, agentName, now) }
    }

    val findQuery = if (find.open) find.field.text.toString() else ""
    val matches = remember(rows, findQuery) { findIn(rows, findQuery) }
    SideEffect {
        find.matches = matches
        if (find.cursor >= matches.size) find.cursor = 0
    }
    LaunchedEffect(findQuery) { find.first() }

    val listState = rememberLazyListState()
    var following by rememberSaveable { mutableStateOf(true) }

    LaunchedEffect(find.asked) {
        val at = matches.getOrNull(find.cursor)
        if (find.asked == 0 || at == null) return@LaunchedEffect
        following = false
        // The first item stands above the rows.
        listState.animateScrollToItem(at + 1)
    }

    val isNearBottom by remember {
        derivedStateOf {
            val info = listState.layoutInfo
            val total = info.totalItemsCount
            total == 0 || (info.visibleItemsInfo.lastOrNull()?.index ?: 0) >= total - 2
        }
    }
    LaunchedEffect(listState) {
        snapshotFlow { listState.isScrollInProgress to isNearBottom }
            .distinctUntilChanged()
            .collect { (scrolling, nearBottom) ->
                if (scrolling && !nearBottom) {
                    following = false
                } else if (nearBottom && !scrolling && ready) {
                    following = true
                }
            }
    }

    // Load older turns smoothly when approaching top of transcript.
    LaunchedEffect(listState, transcript?.page?.more, state.loadingOlder, ready) {
        if (!ready || transcript?.page?.more == null || state.loadingOlder) return@LaunchedEffect
        snapshotFlow { listState.firstVisibleItemIndex }
            .distinctUntilChanged()
            .collect { if (it <= 3) controller.loadOlderIfNeeded() }
    }

    // While following, what arrives is in view in the same frame, and so is the end when the keyboard opens.
    val tail = remember(rows) {
        val last = rows.lastOrNull()
        Triple(rows.size, last?.key, (last as? TranscriptRow.AnswerRow)?.text?.length ?: 0)
    }
    val shown = remember { arrayOf<Any?>(null) }
    SideEffect {
        if (shown[0] == tail) return@SideEffect
        shown[0] = tail
        if (following && rows.isNotEmpty() && !listState.isScrollInProgress) listState.requestScrollToItem(rows.size, PastTheEnd)
    }
    val size by rememberUpdatedState(rows.size)
    LaunchedEffect(listState) {
        snapshotFlow { listState.layoutInfo.viewportSize.height }
            .distinctUntilChanged()
            .collect { if (following && size > 0 && !listState.isScrollInProgress) listState.requestScrollToItem(size, PastTheEnd) }
    }

    LaunchedEffect(rows, following) {
        if (!ready) return@LaunchedEffect
        controller.updateRenderedRows(id, rows, following)
        controller.markSeenIfBottom(id, following)
    }

    val asks = transcript?.live?.asks.orEmpty()
    val density = LocalDensity.current
    val ime = WindowInsets.ime
    val keyboard by remember(density, ime) { derivedStateOf { ime.getBottom(density) > 0 } }
    var typing by remember { mutableStateOf(false) }
    AskLayout(
        modifier = modifier,
        transcript = {
            Box(Modifier.fillMaxSize()) {
                LazyColumn(
                    state = listState,
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
                ) {
                    item(key = "older_header", contentType = "older") {
                        val failed = !state.threadError.isNullOrBlank()
                        val topLabel = when {
                            failed -> state.threadError.orEmpty()
                            transcript == null && !state.isConnected && !state.openingThread ->
                                "The conversation comes when the computer is back."
                            transcript == null || state.loadingOlder -> "Loading…"
                            transcript.page.more != null -> "Scroll up for older messages"
                            else -> ""
                        }
                        if (topLabel.isNotEmpty()) {
                            Text(
                                text = topLabel,
                                color = if (failed) palette.fault else palette.text3,
                                fontSize = 13.sp,
                                textAlign = TextAlign.Center,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 8.dp),
                            )
                        }
                    }
                    items(
                        items = rows,
                        key = { it.key },
                        contentType = { it.contentType },
                    ) { row ->
                        // Rows that fold are tall enough for a finger by themselves.
                        val folds = row is TranscriptRow.FoldRow || row is TranscriptRow.CallRow
                        Box(Modifier.padding(vertical = if (folds) 0.dp else 5.dp)) {
                            TranscriptRowView(
                                row = row,
                                bubbleMessages = state.preferences.bubbleMessages,
                                bodies = state.bodies,
                                highlightQuery = findQuery,
                                onToggleFold = {
                                    following = false
                                    controller.toggleFold(it)
                                },
                                onEnsureBody = controller::ensurePartBody,
                                onExpandBodyLines = controller::expandPartLines,
                                onTakeBack = { request, prompt -> controller.takeBack(id, request, prompt) },
                                peekPicture = controller.pictureCache::peek,
                                loadPicture = controller::loadPicture,
                                onOpenPicture = onPicture,
                                now = now,
                            )
                        }
                    }
                }
                if (!following && rows.isNotEmpty() && !isNearBottom) {
                    ToTheEnd(Modifier.align(Alignment.BottomEnd)) {
                        following = true
                        scope.launch { listState.animateScrollToItem(rows.size, PastTheEnd) }
                    }
                }
            }
        },
        notice = notice,
        ask = {
            if (asks.isNotEmpty()) {
                AskCard(
                    asks = asks,
                    onAnswer = { ask, answer -> controller.answerAsk(id, ask, answer) },
                    modifier = Modifier.padding(start = 12.dp, end = 12.dp, top = 8.dp, bottom = if (low) 8.dp else 0.dp),
                )
            }
        },
        foot = {
            // The field keeps the focus when the keyboard goes, so that alone does not mean that somebody is typing.
            val inUse = typing && keyboard || state.voice.threadId == id && state.voice.phase != VoicePhase.Idle
            if (!low || inUse) {
                DisposableEffect(Unit) { onDispose { typing = false } }
                Composer(
                    state = state,
                    thread = thread,
                    agentName = agentName,
                    banner = statusBanner.takeUnless { low },
                    asking = asks.isNotEmpty(),
                    now = now,
                    controller = controller,
                    onOpenPicture = onPicture,
                    onSent = { following = true },
                    onStop = {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        controller.stopTurn(id)
                    },
                    modifier = Modifier.onFocusChanged { typing = it.hasFocus },
                )
            }
        },
    )
}

/**
 * The foot gets what it needs, a question as much as leaves a strip of the transcript, and the transcript the rest.
 * Where there is not enough for both the question gets all of it. The notice lies over the end of the transcript, and
 * over the question when nothing is left of that.
 */
@Composable
private fun AskLayout(
    transcript: @Composable () -> Unit,
    notice: @Composable () -> Unit,
    ask: @Composable () -> Unit,
    foot: @Composable () -> Unit,
    modifier: Modifier,
) {
    Layout(contents = listOf(transcript, ask, foot, notice), modifier = modifier) { (above, middle, below, over), constraints ->
        val wide = constraints.copy(minWidth = 0, minHeight = 0)
        val feet = below.map { it.measure(wide) }
        val left = (constraints.maxHeight - feet.sumOf { it.height }).coerceAtLeast(0)
        val most = maxOf(left - 72.dp.roundToPx(), minOf(left, 288.dp.roundToPx())).coerceAtMost(480.dp.roundToPx())
        val cards = middle.map { it.measure(wide.copy(maxHeight = most)) }
        val rest = (left - cards.sumOf { it.height }).coerceAtLeast(0)
        val lists = above.map { it.measure(constraints.copy(minHeight = rest, maxHeight = rest)) }
        val notices = over.map { it.measure(wide) }
        layout(constraints.maxWidth, constraints.maxHeight) {
            lists.forEach { it.place(0, 0) }
            var y = rest
            for (part in cards + feet) {
                part.place(0, y)
                y += part.height
            }
            notices.forEach { it.place((constraints.maxWidth - it.width) / 2, (rest - it.height).coerceAtLeast(0)) }
        }
    }
}

/** More than any row is tall, so that a list which is asked for it ends where the last row ends. */
private const val PastTheEnd = 1_000_000

private fun findIn(rows: List<TranscriptRow>, query: String): List<Int> {
    val needle = query.trim().lowercase()
    if (needle.isEmpty()) return emptyList()
    return rows.mapIndexedNotNull { at, row ->
        val text = when (row) {
            is TranscriptRow.MessageRow -> row.prompt.text
            is TranscriptRow.AnswerRow -> row.text
            is TranscriptRow.CallRow -> {
                val tool = (row.item.content as? Content.ToolCall)?.tool
                "${tool?.label.orEmpty()} ${tool?.detail.orEmpty()} ${tool?.note.orEmpty()}"
            }
            is TranscriptRow.SaidRow -> row.text
            is TranscriptRow.FailureRow -> "${row.title} ${row.text} ${row.detail.orEmpty()}"
            is TranscriptRow.DividerRow -> row.text
            else -> ""
        }
        at.takeIf { text.lowercase().contains(needle) }
    }
}

@Composable
private fun ToTheEnd(modifier: Modifier, onClick: () -> Unit) {
    val palette = BattlecruiserTheme.palette
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(20.dp),
        color = palette.raised,
        border = BorderStroke(1.dp, palette.edge),
        modifier = modifier.padding(12.dp),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 9.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.ArrowDownward,
                contentDescription = null,
                tint = palette.text,
                modifier = Modifier.size(16.dp),
            )
            Text("To the end", color = palette.text, fontSize = 13.sp, fontWeight = FontWeight.Medium)
        }
    }
}

@Composable
private fun TranscriptRowView(
    row: TranscriptRow,
    bubbleMessages: Boolean,
    bodies: Map<String, BodyEntry>,
    highlightQuery: String,
    onToggleFold: (String) -> Unit,
    onEnsureBody: (Long, Int, Long) -> Unit,
    onExpandBodyLines: (Long, Int) -> Unit,
    onTakeBack: (String, com.takitanilabs.battlecruiser.proto.Prompt) -> Unit,
    peekPicture: (String, Boolean) -> android.graphics.Bitmap?,
    loadPicture: suspend (String, Boolean) -> android.graphics.Bitmap?,
    onOpenPicture: (Picture) -> Unit,
    now: Long,
) {
    val palette = BattlecruiserTheme.palette
    val proseSp = BattlecruiserTheme.proseSp

    when (row) {
        is TranscriptRow.MessageRow -> {
            val isPending = row.pendingState != null
            val (shownText, remainder) = remember(row.prompt.text, row.expanded, isPending) {
                RowsBuilder.piece(row.prompt.text.trimEnd(), if (row.expanded || isPending) Int.MAX_VALUE else 8)
            }
            val bg = if (isPending) palette.display else palette.mine
            val shape = RoundedCornerShape(12.dp)
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = if (bubbleMessages) Arrangement.End else Arrangement.Start,
            ) {
                Column(
                    modifier = Modifier
                        .then(if (bubbleMessages) Modifier.widthIn(max = 320.dp) else Modifier.fillMaxWidth())
                        .clip(shape)
                        .background(bg)
                        .then(if (isPending) Modifier.border(1.dp, palette.line, shape) else Modifier)
                        .padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (row.prompt.pictures.isNotEmpty()) {
                        Row(
                            modifier = Modifier.horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            for (pic in row.prompt.pictures) {
                                PictureThumb(
                                    picture = pic,
                                    peekCached = peekPicture,
                                    loadBitmap = loadPicture,
                                    onClick = { onOpenPicture(pic) },
                                )
                            }
                        }
                    }
                    if (shownText.isNotEmpty()) {
                        SelectionContainer {
                            Text(
                                text = shownText,
                                color = if (isPending) palette.text2 else palette.text,
                                fontSize = proseSp.sp,
                                lineHeight = (proseSp * 1.48f).sp,
                            )
                        }
                    }
                    if (remainder.isNotEmpty()) {
                        OutlinedButton(
                            onClick = { onToggleFold(row.key) },
                            shape = RoundedCornerShape(8.dp),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("Show $remainder more", color = palette.text2, fontSize = 13.sp)
                        }
                    }
                    if (isPending) {
                        val waitLabel = when (row.pendingState) {
                            "waiting" -> "Waiting to be read"
                            "not_sent" -> "Not sent"
                            "unsure" -> "May not have been sent"
                            "here" -> "On its way"
                            else -> row.pendingState.orEmpty()
                        }
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(
                                text = waitLabel,
                                color = palette.text3,
                                fontSize = 12.sp,
                                modifier = Modifier.weight(1f, fill = false),
                            )
                            if (row.pendingState != "here" && row.request != null) {
                                Box(
                                    modifier = Modifier
                                        .clip(RoundedCornerShape(10.dp))
                                        .clickable(role = Role.Button) { onTakeBack(row.request, row.prompt) }
                                        .heightIn(min = Touch)
                                        .padding(horizontal = 8.dp),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Text("Take back", color = palette.link, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                                }
                            }
                        }
                    }
                }
            }
        }
        is TranscriptRow.AnswerRow -> {
            val (shownText, remainder) = remember(row.text, row.expanded) {
                RowsBuilder.piece(row.text, if (row.expanded) Int.MAX_VALUE else 1000)
            }
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                MarkdownView(
                    text = shownText,
                    muted = row.isThinking,
                    highlightQuery = highlightQuery,
                )
                if (remainder.isNotEmpty()) {
                    OutlinedButton(
                        onClick = { onToggleFold(row.key) },
                        shape = RoundedCornerShape(8.dp),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("Show $remainder more", color = palette.text2, fontSize = 13.sp)
                    }
                }
            }
        }
        is TranscriptRow.FoldRow -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(8.dp))
                    .clickable { onToggleFold(row.key) }
                    .heightIn(min = Touch)
                    .padding(horizontal = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(
                    imageVector = if (row.open) Icons.Rounded.ExpandMore else Icons.Rounded.ChevronRight,
                    contentDescription = if (row.open) "Collapse" else "Expand",
                    tint = palette.text3,
                    modifier = Modifier.size(16.dp),
                )
                Text(
                    text = row.label,
                    color = palette.text,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                    maxLines = 1,
                )
                if (row.detail.isNotBlank()) {
                    Text(
                        text = row.detail,
                        color = palette.text2,
                        fontSize = 13.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                } else {
                    Spacer(Modifier.weight(1f))
                }
                if (row.failedCount > 0) {
                    Text(
                        text = "${row.failedCount} failed",
                        color = palette.fault,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }
            }
        }
        is TranscriptRow.CallRow -> {
            val tool = (row.item.content as? Content.ToolCall)?.tool ?: return
            val failed = row.item.status == "failed"
            Column(modifier = Modifier.fillMaxWidth()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(8.dp))
                        .clickable { onToggleFold(row.key) }
                        .heightIn(min = Touch)
                        .padding(horizontal = 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(
                        imageVector = if (row.open) Icons.Rounded.ExpandMore else Icons.Rounded.ChevronRight,
                        contentDescription = if (row.open) "Collapse call" else "Expand call",
                        tint = palette.text3,
                        modifier = Modifier.size(16.dp),
                    )
                    Text(
                        text = tool.label.ifBlank { tool.name },
                        color = palette.text,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.widthIn(max = 200.dp),
                    )
                    if (tool.detail.isNotBlank()) {
                        Text(
                            text = tool.detail,
                            color = palette.text2,
                            fontSize = 12.sp,
                            fontFamily = JetBrainsMonoFontFamily,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                    } else {
                        Spacer(Modifier.weight(1f))
                    }
                    if (tool.note.isNotBlank()) {
                        Text(
                            text = tool.note,
                            color = if (failed) palette.fault else palette.text2,
                            fontSize = 12.sp,
                            maxLines = 1,
                        )
                    }
                    if (row.pictureCount > 0) {
                        Text(
                            text = Formatter.counted(row.pictureCount, "picture"),
                            color = palette.text3,
                            fontSize = 12.sp,
                        )
                    }
                    val changed = tool.changed
                    if (changed != null) {
                        Text(
                            text = "+${changed.added} -${changed.removed}",
                            fontFamily = JetBrainsMonoFontFamily,
                            color = palette.text2,
                            fontSize = 11.sp,
                        )
                    }
                    if (!row.time.isNullOrBlank()) {
                        Text(
                            text = row.time,
                            color = palette.text3,
                            fontSize = 12.sp,
                            style = TextStyle(fontFeatureSettings = "tnum"),
                        )
                    }
                }
                if (row.open) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(start = 18.dp, top = 4.dp, bottom = 6.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        row.item.parts.forEachIndexed { partIdx, part ->
                            CallPartView(
                                itemId = row.item.id,
                                partIndex = partIdx,
                                part = part,
                                entry = bodies["${row.item.id}.$partIdx"],
                                onEnsureBody = onEnsureBody,
                                onExpandLines = { onExpandBodyLines(row.item.id, partIdx) },
                            )
                        }
                    }
                }
            }
        }
        is TranscriptRow.FooterRow -> {
            val parts = buildList {
                val t = Formatter.clock(row.at, now)
                if (t.isNotEmpty()) add(t)
                if (!row.accountLabel.isNullOrBlank()) add(row.accountLabel)
            }.joinToString(", ")
            if (parts.isNotEmpty()) {
                Text(
                    text = parts,
                    color = palette.text3,
                    fontSize = 12.sp,
                    modifier = Modifier.padding(top = 2.dp),
                )
            }
        }
        is TranscriptRow.DividerRow -> {
            Text(
                text = row.text,
                color = palette.text3,
                fontSize = 12.sp,
                textAlign = TextAlign.Center,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(vertical = 4.dp),
            )
        }
        is TranscriptRow.SaidRow -> {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (row.warning) {
                    Icon(
                        imageVector = Icons.Rounded.WarningAmber,
                        contentDescription = "Warning",
                        tint = palette.ask,
                        modifier = Modifier.size(16.dp),
                    )
                }
                Text(
                    text = row.text,
                    color = if (row.warning) palette.text else palette.text2,
                    fontSize = 13.sp,
                )
            }
        }
        is TranscriptRow.FailureRow -> {
            @Suppress("DEPRECATION")
            val clipboard = LocalClipboardManager.current
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(palette.panel)
                    .border(1.dp, palette.line, RoundedCornerShape(12.dp))
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    StatusMark(kind = row.mark, size = 15.dp)
                    Text(
                        text = row.title,
                        color = palette.colorForMark(row.mark),
                        fontWeight = FontWeight.SemiBold,
                        fontSize = 14.sp,
                    )
                }
                if (row.text.isNotBlank()) {
                    Text(text = row.text, color = palette.text, fontSize = 14.sp, lineHeight = 20.sp)
                }
                if (!row.detail.isNullOrBlank()) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(8.dp))
                            .background(palette.well)
                            .padding(8.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Box(Modifier.horizontalScroll(rememberScrollState())) {
                            SelectionContainer {
                                Text(
                                    text = row.detail,
                                    fontFamily = JetBrainsMonoFontFamily,
                                    fontSize = 12.sp,
                                    lineHeight = 18.sp,
                                    color = palette.text,
                                )
                            }
                        }
                        Row(
                            modifier = Modifier
                                .align(Alignment.End)
                                .clip(RoundedCornerShape(10.dp))
                                .clickable(role = Role.Button) { clipboard.setText(AnnotatedString(row.detail)) }
                                .heightIn(min = Touch)
                                .padding(horizontal = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.ContentCopy,
                                contentDescription = "Copy error detail",
                                tint = palette.text3,
                                modifier = Modifier.size(13.dp),
                            )
                            Text("Copy", color = palette.text3, fontSize = 12.sp)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun CallPartView(
    itemId: Long,
    partIndex: Int,
    part: Part,
    entry: BodyEntry?,
    onEnsureBody: (Long, Int, Long) -> Unit,
    onExpandLines: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val proseSp = BattlecruiserTheme.proseSp
    val codeSp = (proseSp - 2).coerceAtLeast(11)

    if (part.picture != null) {
        Text(
            text = RowsBuilder.described(part.picture),
            color = palette.text2,
            fontSize = 12.sp,
        )
        return
    }

    LaunchedEffect(itemId, partIndex, part.bytes) {
        onEnsureBody(itemId, partIndex, part.bytes)
    }

    if (entry == null || (entry.loadedBytes < 0 && entry.loading)) {
        Text("Loading…", color = palette.text3, fontSize = 12.sp)
        return
    }
    if (entry.loadedBytes < 0 && !entry.error.isNullOrBlank()) {
        Text(
            text = entry.error,
            color = palette.fault,
            fontSize = 12.sp,
            modifier = Modifier
                .clickable(role = Role.Button) { onEnsureBody(itemId, partIndex, part.bytes) }
                .heightIn(min = Touch)
                .wrapContentHeight(),
        )
        return
    }

    val isTail = part.format is PartFormat.Output
    val (slice, remainder) = remember(entry.text, entry.visibleLines, isTail) {
        RowsBuilder.piece(entry.text, entry.visibleLines, tail = isTail)
    }
    val cutHint = remember(part) { RowsBuilder.hint(part) }

    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (part.before > 0L && cutHint != null) {
            Text(cutHint, color = palette.text3, fontSize = 12.sp)
        }
        if (isTail && remainder.isNotEmpty()) {
            OutlinedButton(
                onClick = onExpandLines,
                shape = RoundedCornerShape(8.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("Show $remainder more", color = palette.text2, fontSize = 12.sp)
            }
        }
        if (part.format is PartFormat.Markdown) {
            MarkdownView(text = slice)
        } else {
            val formatted = remember(slice, part.format, palette) {
                when (part.format) {
                    PartFormat.Diff -> CodeHighlighter.highlightDiff(slice, palette)
                    PartFormat.Command -> CodeHighlighter.highlightCode(slice, "sh", palette)
                    is PartFormat.Source -> {
                        val numbered = slice.split('\n').mapIndexed { idx, line ->
                            "${(part.format.from + idx).toString().padStart(4)}  $line"
                        }.joinToString("\n")
                        AnnotatedString(numbered)
                    }
                    else -> AnnotatedString(slice)
                }
            }
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(8.dp))
                    .background(palette.well)
                    .border(1.dp, palette.line, RoundedCornerShape(8.dp))
                    .horizontalScroll(rememberScrollState())
                    .padding(10.dp),
            ) {
                SelectionContainer {
                    Text(
                        text = formatted,
                        fontFamily = JetBrainsMonoFontFamily,
                        fontSize = codeSp.sp,
                        lineHeight = (codeSp * 1.48f).sp,
                        color = palette.text,
                    )
                }
            }
        }
        if (!isTail && remainder.isNotEmpty()) {
            OutlinedButton(
                onClick = onExpandLines,
                shape = RoundedCornerShape(8.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("Show $remainder more", color = palette.text2, fontSize = 12.sp)
            }
        }
        if (part.before == 0L && cutHint != null) {
            Text(cutHint, color = palette.text3, fontSize = 12.sp)
        }
    }
}
