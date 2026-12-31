package com.takitanilabs.battlecruiser.ui.screens

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.WarningAmber
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import com.takitanilabs.battlecruiser.BattlecruiserController
import com.takitanilabs.battlecruiser.BodyEntry
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.audio.VoicePhase
import com.takitanilabs.battlecruiser.audio.VoiceState
import com.takitanilabs.battlecruiser.model.CodeHighlighter
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.model.RowsBuilder
import com.takitanilabs.battlecruiser.model.StatusBanner
import com.takitanilabs.battlecruiser.model.TranscriptRow
import com.takitanilabs.battlecruiser.proto.Content
import com.takitanilabs.battlecruiser.proto.Part
import com.takitanilabs.battlecruiser.proto.PartFormat
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.proto.ThreadState
import com.takitanilabs.battlecruiser.ui.components.AskCard
import com.takitanilabs.battlecruiser.ui.components.FullScreenPictureDialog
import com.takitanilabs.battlecruiser.ui.components.MarkdownView
import com.takitanilabs.battlecruiser.ui.components.PictureThumb
import com.takitanilabs.battlecruiser.ui.components.StatusMark
import com.takitanilabs.battlecruiser.ui.components.colorForMark
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.InterFontFamily
import com.takitanilabs.battlecruiser.ui.theme.JetBrainsMonoFontFamily
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ThreadScreen(
    state: UiState,
    controller: BattlecruiserController,
    showBackButton: Boolean,
    onBack: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val context = LocalContext.current
    val haptics = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()

    val thread = state.selectedThread
    val transcript = state.transcript
    val agentName = remember(state.accounts, thread?.config?.account) {
        Formatter.agentName(state.accounts, thread?.config?.account)
    }
    val accountLabel = remember(state.accounts, thread?.config?.account) {
        thread?.config?.account?.let { Formatter.accountNames(state.accounts)(it) }.orEmpty()
    }
    val subtitle = remember(thread, state.projects, accountLabel) {
        buildList {
            if (thread?.closed != null) add("Closed")
            thread?.project?.let { state.projects[it]?.name }?.takeIf { it.isNotBlank() }?.let { add(it) }
            if (accountLabel.isNotBlank()) add(accountLabel)
            thread?.branch?.let { add(it) }
        }.joinToString(" · ")
    }

    // Tick at 1Hz ONLY while a turn is running or microphone is actively listening; idle paints nothing.
    val hasRunningTimer = remember(transcript, state.voice, thread?.id) {
        val lastTurnOpen = transcript?.page?.turns?.lastOrNull()?.end == null &&
            transcript?.page?.turns?.isNotEmpty() == true
        val voiceListening = state.voice.threadId == thread?.id && state.voice.phase == VoicePhase.Listening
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

    val rows = remember(transcript, state.accounts, state.openKeys, state.waitingSends, now) {
        if (transcript == null) {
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

    // In-thread find state
    var findOpen by remember(thread?.id) { mutableStateOf(false) }
    val findFieldState = rememberTextFieldState()
    LaunchedEffect(thread?.id) {
        findFieldState.setTextAndPlaceCursorAtEnd("")
    }
    val findQuery = findFieldState.text.toString()
    var findCursor by remember(thread?.id, findQuery) { mutableIntStateOf(0) }

    // State-based composer text field synced bidirectionally with 3-way draft store.
    val composerState = rememberTextFieldState(initialText = state.draft.mine.text)
    LaunchedEffect(thread?.id, state.draft.mine.text) {
        val target = state.draft.mine.text.replace("\r\n", "\n").replace("\r", "\n")
        if (composerState.text.toString() != target) {
            composerState.setTextAndPlaceCursorAtEnd(target)
        }
    }
    LaunchedEffect(thread?.id, composerState) {
        snapshotFlow { composerState.text.toString() }
            .distinctUntilChanged()
            .collect { typed ->
                controller.updateDraftText(typed)
            }
    }
    val matchingIndices = remember(rows, findQuery) {
        val needle = findQuery.trim().lowercase()
        if (needle.isEmpty()) {
            emptyList()
        } else {
            rows.mapIndexedNotNull { idx, row ->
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
                if (text.lowercase().contains(needle)) idx else null
            }
        }
    }

    var lightboxPicture by remember { mutableStateOf<Picture?>(null) }

    val listState = rememberLazyListState()
    var following by remember(thread?.id) { mutableStateOf(true) }

    val isNearBottom by remember {
        derivedStateOf {
            val info = listState.layoutInfo
            val total = info.totalItemsCount
            if (total == 0) true
            else {
                val lastVisible = info.visibleItemsInfo.lastOrNull()?.index ?: 0
                lastVisible >= total - 2
            }
        }
    }

    LaunchedEffect(listState, thread?.id) {
        snapshotFlow { listState.isScrollInProgress to isNearBottom }
            .distinctUntilChanged()
            .collect { (scrolling, nearBottom) ->
                if (scrolling && !nearBottom) {
                    following = false
                } else if (nearBottom && !scrolling) {
                    following = true
                }
            }
    }

    // Load older turns smoothly when approaching top of transcript.
    LaunchedEffect(listState, transcript?.page?.more, state.loadingOlder) {
        snapshotFlow { listState.firstVisibleItemIndex }
            .distinctUntilChanged()
            .collect { firstIdx ->
                if (firstIdx <= 3 && transcript?.page?.more != null && !state.loadingOlder) {
                    controller.loadOlderIfNeeded()
                }
            }
    }

    // Auto-scroll to end while following when new items or streaming tokens arrive.
    val tailSignature = remember(rows) {
        val last = rows.lastOrNull()
        val lastLen = when (last) {
            is TranscriptRow.AnswerRow -> last.text.length
            else -> 0
        }
        Triple(rows.size, last?.key, lastLen)
    }
    LaunchedEffect(tailSignature, following) {
        if (following && rows.isNotEmpty()) {
            // +1 accounts for the top header item ("older")
            listState.scrollToItem(rows.size)
        }
    }

    LaunchedEffect(rows, following) {
        controller.updateRenderedKeys(rows.mapTo(HashSet()) { it.key }, following)
        controller.markSeenIfBottom(following)
    }

    val micPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) controller.toggleVoice()
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.display)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding(),
    ) {
        // Offline banner
        if (!state.isConnected) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(palette.faultGround)
                    .clickable { controller.refreshNow() }
                    .padding(horizontal = 14.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                StatusMark(MarkKind.Failed, size = 12.dp)
                Text("Not connected. Trying again.", color = palette.fault, fontSize = 12.sp)
            }
        }

        // Top Bar
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 4.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (showBackButton) {
                IconButton(onClick = onBack) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.ArrowBack,
                        contentDescription = "Back to threads",
                        tint = palette.text,
                    )
                }
            } else {
                Spacer(Modifier.width(12.dp))
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = thread?.title?.ifBlank { "Thread" } ?: "Thread",
                    color = palette.text,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 16.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (subtitle.isNotEmpty()) {
                    Text(
                        text = subtitle,
                        color = palette.text2,
                        fontSize = 12.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            IconButton(onClick = {
                findOpen = !findOpen
                if (!findOpen) findFieldState.setTextAndPlaceCursorAtEnd("")
            }) {
                Icon(
                    imageVector = if (findOpen) Icons.Rounded.Close else Icons.Rounded.Search,
                    contentDescription = if (findOpen) "Close find" else "Find in conversation",
                    tint = palette.text2,
                )
            }
        }

        if (findOpen) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(palette.sidebar)
                    .padding(horizontal = 12.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .clip(RoundedCornerShape(8.dp))
                        .background(palette.display)
                        .border(1.dp, palette.line, RoundedCornerShape(8.dp))
                        .padding(horizontal = 10.dp, vertical = 8.dp),
                ) {
                    if (findQuery.isEmpty()) {
                        Text("Find in conversation", color = palette.text3, fontSize = 14.sp)
                    }
                    BasicTextField(
                        state = findFieldState,
                        lineLimits = TextFieldLineLimits.SingleLine,
                        textStyle = TextStyle(
                            fontFamily = InterFontFamily,
                            fontSize = 14.sp,
                            color = palette.text,
                        ),
                        cursorBrush = SolidColor(palette.focus),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                if (findQuery.isNotBlank()) {
                    val countText = if (matchingIndices.isEmpty()) {
                        "0"
                    } else {
                        "${(findCursor % matchingIndices.size) + 1}/${matchingIndices.size}"
                    }
                    Text(
                        text = countText,
                        color = palette.text2,
                        fontSize = 12.sp,
                        style = TextStyle(fontFeatureSettings = "tnum"),
                    )
                    IconButton(
                        onClick = {
                            if (matchingIndices.isNotEmpty()) {
                                findCursor = (findCursor - 1 + matchingIndices.size) % matchingIndices.size
                                following = false
                                scope.launch { listState.animateScrollToItem(matchingIndices[findCursor] + 1) }
                            }
                        },
                        enabled = matchingIndices.isNotEmpty(),
                    ) {
                        Icon(Icons.Rounded.KeyboardArrowUp, contentDescription = "Previous match", tint = palette.text)
                    }
                    IconButton(
                        onClick = {
                            if (matchingIndices.isNotEmpty()) {
                                findCursor = (findCursor + 1) % matchingIndices.size
                                following = false
                                scope.launch { listState.animateScrollToItem(matchingIndices[findCursor] + 1) }
                            }
                        },
                        enabled = matchingIndices.isNotEmpty(),
                    ) {
                        Icon(Icons.Rounded.KeyboardArrowDown, contentDescription = "Next match", tint = palette.text)
                    }
                }
            }
        }

        HorizontalDivider(color = palette.line, thickness = 1.dp)

        // Transcript + floating "To the end" pill
        Box(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth(),
        ) {
            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                item(key = "older_header", contentType = "older") {
                    val topLabel = when {
                        !state.threadError.isNullOrBlank() -> state.threadError
                        transcript == null || state.loadingOlder -> "Loading…"
                        transcript.page.more != null -> "Scroll up for older messages"
                        else -> ""
                    }
                    if (topLabel.isNotEmpty()) {
                        Text(
                            text = topLabel,
                            color = if (!state.threadError.isNullOrBlank()) palette.fault else palette.text3,
                            fontSize = 13.sp,
                            textAlign = TextAlign.Center,
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 6.dp),
                        )
                    }
                }

                items(
                    items = rows,
                    key = { it.key },
                    contentType = { it.contentType },
                ) { row ->
                    TranscriptRowView(
                        row = row,
                        bubbleMessages = state.preferences.bubbleMessages,
                        bodies = state.bodies,
                        highlightQuery = if (findOpen) findQuery else "",
                        onToggleFold = {
                            following = false
                            controller.toggleFold(it)
                        },
                        onEnsureBody = controller::ensurePartBody,
                        onExpandBodyLines = controller::expandPartLines,
                        onTakeBack = controller::takeBack,
                        peekPicture = controller.pictureCache::peek,
                        loadPicture = controller::loadPicture,
                        onOpenPicture = { lightboxPicture = it },
                        now = now,
                    )
                }
            }

            if (!following && rows.isNotEmpty()) {
                Surface(
                    onClick = {
                        following = true
                        scope.launch { listState.animateScrollToItem(rows.size) }
                    },
                    shape = RoundedCornerShape(20.dp),
                    color = palette.raised,
                    tonalElevation = 2.dp,
                    modifier = Modifier
                        .align(Alignment.BottomEnd)
                        .padding(14.dp)
                        .border(1.dp, palette.line, RoundedCornerShape(20.dp)),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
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
        }

        // Sticky Footer: Status + Ask + Chips + Voice + Composer
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .background(palette.sidebar)
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (statusBanner != null) {
                StatusBannerBar(
                    banner = statusBanner,
                    onStop = {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        controller.stopTurn()
                    },
                )
            }

            val asks = transcript?.live?.asks.orEmpty()
            if (asks.isNotEmpty()) {
                AskCard(asks = asks, onAnswer = controller::answerAsk)
            }

            // Quick replies + Next-prompt suggestion chips
            val voiceForHere = state.voice.takeIf { it.threadId == thread?.id && it.phase != VoicePhase.Idle }
            val canReply = state.isConnected &&
                !state.openingThread &&
                thread?.state is ThreadState.Idle &&
                transcript != null &&
                asks.isEmpty() &&
                state.draftLoaded &&
                voiceForHere?.active != true &&
                state.draft.mine.isEmpty &&
                state.waitingSends.isEmpty()

            val suggestion = thread?.suggestion?.takeIf {
                state.nextPromptEnabled && state.dismissedSuggestionTurn != it.turn && canReply
            }
            val quickReplies = if (canReply && state.quickRepliesEnabled) state.quickReplies else emptyList()

            if (suggestion != null || quickReplies.isNotEmpty()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (suggestion != null) {
                        Row(
                            modifier = Modifier
                                .clip(RoundedCornerShape(18.dp))
                                .background(palette.mine)
                                .border(1.dp, palette.link.copy(alpha = 0.45f), RoundedCornerShape(18.dp))
                                .clickable { controller.acceptSuggestion(suggestion.text) }
                                .padding(start = 12.dp, end = 6.dp, top = 7.dp, bottom = 7.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Text(
                                text = suggestion.text,
                                color = palette.link,
                                fontSize = 13.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.widthIn(max = 260.dp),
                            )
                            Icon(
                                imageVector = Icons.Rounded.Close,
                                contentDescription = "Dismiss suggestion",
                                tint = palette.link,
                                modifier = Modifier
                                    .size(16.dp)
                                    .clickable { controller.dismissSuggestion(suggestion.turn) },
                            )
                        }
                    }
                    for (qr in quickReplies) {
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(18.dp))
                                .background(palette.raised)
                                .border(
                                    1.dp,
                                    if (qr.pinned) palette.focus else palette.line,
                                    RoundedCornerShape(18.dp),
                                )
                                .combinedClickable(
                                    onClick = {
                                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                        following = true
                                        controller.sendDraft(quickReplyText = qr.text)
                                    },
                                    onLongClick = {
                                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                                        controller.acceptSuggestion(qr.text)
                                    },
                                )
                                .padding(horizontal = 12.dp, vertical = 7.dp),
                        ) {
                            Text(
                                text = qr.text,
                                color = palette.text,
                                fontSize = 13.sp,
                                maxLines = 1,
                            )
                        }
                    }
                }
            }

            // Composer Card
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .background(palette.raised)
                    .border(1.dp, palette.line, RoundedCornerShape(14.dp))
                    .padding(horizontal = 10.dp, vertical = 6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (state.draft.why.isNotBlank()) {
                    Text(
                        text = state.draft.why,
                        color = palette.fault,
                        fontSize = 13.sp,
                        modifier = Modifier.padding(horizontal = 4.dp),
                    )
                }

                if (state.draft.mine.pictures.isNotEmpty()) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        for (pic in state.draft.mine.pictures) {
                            PictureThumb(
                                picture = pic,
                                peekCached = controller.pictureCache::peek,
                                loadBitmap = controller::loadPicture,
                                onClick = { lightboxPicture = pic },
                                modifier = Modifier.height(72.dp),
                            )
                        }
                    }
                }

                if (voiceForHere != null) {
                    VoiceBar(
                        voice = voiceForHere,
                        now = now,
                        onStop = controller::stopVoice,
                        onRetry = controller::retryVoice,
                        onCancel = controller::cancelVoice,
                    )
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.Bottom,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .padding(vertical = 10.dp, horizontal = 4.dp),
                    ) {
                        if (state.draft.mine.text.isEmpty()) {
                            Text(
                                text = suggestion?.text ?: "Message $agentName",
                                color = palette.text3,
                                fontSize = state.preferences.proseSp.sp,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        BasicTextField(
                            state = composerState,
                            lineLimits = TextFieldLineLimits.MultiLine(minHeightInLines = 1, maxHeightInLines = 6),
                            textStyle = TextStyle(
                                fontFamily = InterFontFamily,
                                fontSize = state.preferences.proseSp.sp,
                                lineHeight = (state.preferences.proseSp * 1.45f).sp,
                                color = palette.text,
                            ),
                            cursorBrush = SolidColor(palette.focus),
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }

                    if (state.dictationAvailable) {
                        val isListening = voiceForHere?.phase == VoicePhase.Listening
                        val micBusy = voiceForHere?.phase == VoicePhase.Writing
                        IconButton(
                            onClick = {
                                if (isListening) {
                                    controller.stopVoice()
                                } else {
                                    val granted = ContextCompat.checkSelfPermission(
                                        context,
                                        Manifest.permission.RECORD_AUDIO,
                                    ) == PackageManager.PERMISSION_GRANTED
                                    if (granted) {
                                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                        controller.toggleVoice()
                                    } else {
                                        micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                                    }
                                }
                            },
                            enabled = !micBusy,
                            modifier = Modifier
                                .size(44.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .background(if (isListening) palette.faultGround else palette.well),
                        ) {
                            Icon(
                                imageVector = if (isListening) Icons.Rounded.Stop else Icons.Rounded.Mic,
                                contentDescription = if (isListening) "Stop dictation" else "Dictate",
                                tint = if (isListening) palette.fault else palette.text2,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }

                    val canSend = !state.draft.mine.isBlank && voiceForHere?.active != true
                    IconButton(
                        onClick = {
                            haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            following = true
                            controller.sendDraft()
                        },
                        enabled = canSend,
                        modifier = Modifier
                            .size(44.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .background(if (canSend) palette.primary else palette.fill),
                    ) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Rounded.Send,
                            contentDescription = "Send message",
                            tint = if (canSend) palette.onPrimary else palette.text3,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
            }
        }
    }

    val openPic = lightboxPicture
    if (openPic != null) {
        FullScreenPictureDialog(
            picture = openPic,
            peekCached = controller.pictureCache::peek,
            loadBitmap = controller::loadPicture,
            onDismiss = { lightboxPicture = null },
        )
    }
}

@Composable
private fun StatusBannerBar(
    banner: StatusBanner,
    onStop: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        StatusMark(kind = banner.mark, size = 14.dp)
        Column(Modifier.weight(1f)) {
            Text(
                text = banner.text,
                color = palette.colorForMark(banner.mark),
                fontSize = 13.sp,
                fontWeight = FontWeight.Medium,
                style = TextStyle(fontFeatureSettings = "tnum"),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (banner.detail.isNotBlank()) {
                Text(
                    text = banner.detail,
                    color = palette.text2,
                    fontSize = 12.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (banner.canStop) {
            OutlinedButton(
                onClick = onStop,
                shape = RoundedCornerShape(8.dp),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                modifier = Modifier.heightIn(min = 38.dp),
            ) {
                Text("Stop", color = palette.text, fontSize = 13.sp)
            }
        }
    }
}

@Composable
private fun VoiceBar(
    voice: VoiceState,
    now: Long,
    onStop: () -> Unit,
    onRetry: () -> Unit,
    onCancel: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(if (voice.phase == VoicePhase.Failed) palette.faultGround else palette.well)
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        when (voice.phase) {
            VoicePhase.Listening -> {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .clip(CircleShape)
                        .background(palette.fault),
                )
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = "Listening ${Formatter.running(now - voice.startedAt)}",
                            color = palette.text,
                            fontSize = 13.sp,
                            fontWeight = FontWeight.Medium,
                            style = TextStyle(fontFeatureSettings = "tnum"),
                        )
                        // Live audio meter bars driven directly by AudioRecord RMS.
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            val bars = 8
                            for (i in 0 until bars) {
                                val threshold = (i + 1) / bars.toFloat()
                                val lit = voice.level >= threshold * 0.85f
                                Box(
                                    modifier = Modifier
                                        .width(3.dp)
                                        .height((6 + i * 1.5f).dp)
                                        .clip(RoundedCornerShape(1.5.dp))
                                        .background(if (lit) palette.fault else palette.line),
                                )
                            }
                        }
                    }
                    if (voice.mutedWarning) {
                        Text(
                            text = "No sound heard. Check if your microphone is muted.",
                            color = palette.ask,
                            fontSize = 12.sp,
                        )
                    }
                }
                Text(
                    text = "Cancel",
                    color = palette.text2,
                    fontSize = 13.sp,
                    modifier = Modifier
                        .clip(RoundedCornerShape(6.dp))
                        .clickable(onClick = onCancel)
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                )
                Text(
                    text = "Done",
                    color = palette.primary,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier
                        .clip(RoundedCornerShape(6.dp))
                        .clickable(onClick = onStop)
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                )
            }
            VoicePhase.Writing -> {
                Text(
                    text = "Writing it down…",
                    color = palette.working,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = "Cancel",
                    color = palette.text2,
                    fontSize = 13.sp,
                    modifier = Modifier
                        .clip(RoundedCornerShape(6.dp))
                        .clickable(onClick = onCancel)
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                )
            }
            VoicePhase.Failed -> {
                Text(
                    text = voice.error,
                    color = palette.fault,
                    fontSize = 12.sp,
                    modifier = Modifier.weight(1f),
                )
                if (voice.hasRetryAudio) {
                    Text(
                        text = "Try again",
                        color = palette.primary,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Medium,
                        modifier = Modifier
                            .clip(RoundedCornerShape(6.dp))
                            .clickable(onClick = onRetry)
                            .padding(horizontal = 8.dp, vertical = 6.dp),
                    )
                }
                Text(
                    text = "Close",
                    color = palette.text2,
                    fontSize = 13.sp,
                    modifier = Modifier
                        .clip(RoundedCornerShape(6.dp))
                        .clickable(onClick = onCancel)
                        .padding(horizontal = 6.dp, vertical = 6.dp),
                )
            }
            VoicePhase.Idle -> {}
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
                            Text(waitLabel, color = palette.text3, fontSize = 12.sp)
                            if (row.pendingState != "here" && row.request != null) {
                                Text(
                                    text = "Take back",
                                    color = palette.link,
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.Medium,
                                    modifier = Modifier
                                        .clip(RoundedCornerShape(4.dp))
                                        .clickable { onTakeBack(row.request, row.prompt) }
                                        .padding(horizontal = 6.dp, vertical = 4.dp),
                                )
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
                    .padding(vertical = 8.dp, horizontal = 2.dp),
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
                        .padding(vertical = 8.dp, horizontal = 2.dp),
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
                                .clip(RoundedCornerShape(6.dp))
                                .clickable { clipboard.setText(AnnotatedString(row.detail)) }
                                .padding(horizontal = 8.dp, vertical = 4.dp),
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
            modifier = Modifier.clickable { onEnsureBody(itemId, partIndex, part.bytes) },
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
