package com.takitanilabs.battlecruiser.ui.screens

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import com.takitanilabs.battlecruiser.BattlecruiserController
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.audio.VoicePhase
import com.takitanilabs.battlecruiser.audio.VoiceState
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.model.StatusBanner
import com.takitanilabs.battlecruiser.proto.Picture
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState
import com.takitanilabs.battlecruiser.ui.components.BarButton
import com.takitanilabs.battlecruiser.ui.components.PictureThumb
import com.takitanilabs.battlecruiser.ui.components.StatusMark
import com.takitanilabs.battlecruiser.ui.components.TabularNumbers
import com.takitanilabs.battlecruiser.ui.components.Touch
import com.takitanilabs.battlecruiser.ui.components.colorForMark
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.InterFontFamily

/** What the agent does, the replies that are one tap away, and the field. */
@Composable
fun Composer(
    state: UiState,
    thread: ThreadInfo?,
    agentName: String,
    banner: StatusBanner?,
    asking: Boolean,
    now: Long,
    controller: BattlecruiserController,
    onOpenPicture: (Picture) -> Unit,
    onSent: () -> Unit,
    onStop: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val id = state.selectedThreadId ?: return
    val palette = BattlecruiserTheme.palette
    val haptics = LocalHapticFeedback.current
    val draft = state.draft.mine
    val voice = state.voice.takeIf { it.threadId == id && it.phase != VoicePhase.Idle }
    val canReply = state.isConnected &&
        !state.openingThread &&
        thread?.state is ThreadState.Idle &&
        state.transcript != null &&
        !asking &&
        state.draftLoaded &&
        voice?.active != true &&
        draft.isEmpty &&
        state.waitingSends.isEmpty()
    val suggestion = thread?.suggestion?.takeIf {
        state.nextPromptEnabled && state.dismissedSuggestionTurn != it.turn && canReply
    }
    val replies = if (canReply && state.quickRepliesEnabled) state.quickReplies else emptyList()

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(palette.sidebar)
            .padding(horizontal = 12.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (banner != null) StatusBannerBar(banner, onStop)
        if (suggestion != null || replies.isNotEmpty()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (suggestion != null) {
                    ReplyChip(
                        text = suggestion.text,
                        ink = palette.link,
                        ground = palette.mine,
                        line = palette.link.copy(alpha = 0.45f),
                        onClick = { controller.acceptSuggestion(id, suggestion.text) },
                        onDismiss = { controller.dismissSuggestion(id, suggestion.turn) },
                    )
                }
                for (reply in replies) {
                    ReplyChip(
                        text = reply.text,
                        ink = palette.text,
                        ground = palette.raised,
                        line = if (reply.pinned) palette.focus else palette.line,
                        onClick = {
                            haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onSent()
                            controller.sendDraft(id, reply.text)
                        },
                        onLongClick = {
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            controller.acceptSuggestion(id, reply.text)
                        },
                    )
                }
            }
        }

        val shape = RoundedCornerShape(16.dp)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(shape)
                .background(palette.raised)
                .border(1.dp, palette.line, shape),
        ) {
            if (state.draft.why.isNotBlank()) {
                Text(
                    text = state.draft.why,
                    color = palette.fault,
                    fontSize = 13.sp,
                    lineHeight = 18.sp,
                    modifier = Modifier.padding(start = 14.dp, end = 14.dp, top = 10.dp),
                )
            }
            if (draft.pictures.isNotEmpty()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .padding(start = 12.dp, end = 12.dp, top = 10.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    for (picture in draft.pictures) {
                        PictureThumb(
                            picture = picture,
                            peekCached = controller.pictureCache::peek,
                            loadBitmap = controller::loadPicture,
                            onClick = { onOpenPicture(picture) },
                            modifier = Modifier.height(72.dp),
                        )
                    }
                }
            }
            if (voice != null) {
                VoiceBar(voice, now, controller::stopVoice, controller::retryVoice, controller::cancelVoice)
            }
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Bottom) {
                DraftField(
                    state = state,
                    thread = id,
                    hint = suggestion?.text ?: "Message $agentName",
                    controller = controller,
                    modifier = Modifier.weight(1f),
                )
                if (state.dictationAvailable) MicButton(state.voice, id, controller)
                val canSend = !draft.isBlank && voice?.active != true
                ComposerButton(
                    icon = Icons.AutoMirrored.Rounded.Send,
                    label = "Send message",
                    enabled = canSend,
                    ink = if (canSend) palette.onPrimary else palette.text3,
                    ground = if (canSend) palette.primary else Color.Transparent,
                    onClick = {
                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        onSent()
                        controller.sendDraft(id)
                    },
                )
            }
        }
    }
}

@Composable
private fun DraftField(
    state: UiState,
    thread: Long,
    hint: String,
    controller: BattlecruiserController,
    modifier: Modifier,
) {
    val palette = BattlecruiserTheme.palette
    val host = state.activeHost?.id
    val field = remember { TextFieldState(state.draft.mine.text.unixLines()) }
    // What the field said last. A draft that differs from it was changed by somebody else.
    val said = remember { arrayOf(field.text.toString()) }
    LaunchedEffect(field) {
        snapshotFlow { field.text.toString() }.collect { typed ->
            if (typed == said[0]) return@collect
            said[0] = typed
            controller.updateDraftText(host, thread, typed)
        }
    }
    LaunchedEffect(field, state.draft.mine.text) {
        val stored = controller.draftText(host, thread)?.unixLines() ?: return@LaunchedEffect
        if (stored == said[0]) return@LaunchedEffect
        said[0] = stored
        if (field.text.toString() != stored) field.setTextAndPlaceCursorAtEnd(stored)
    }
    val size = state.preferences.proseSp
    Box(
        modifier = modifier
            .heightIn(min = Touch)
            .padding(start = 14.dp, end = 4.dp, top = 12.dp, bottom = 12.dp),
        contentAlignment = Alignment.CenterStart,
    ) {
        if (field.text.isEmpty()) {
            Text(
                text = hint,
                color = palette.text3,
                fontSize = size.sp,
                lineHeight = (size * 1.45f).sp,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        BasicTextField(
            state = field,
            lineLimits = TextFieldLineLimits.MultiLine(minHeightInLines = 1, maxHeightInLines = 6),
            textStyle = TextStyle(
                fontFamily = InterFontFamily,
                fontSize = size.sp,
                lineHeight = (size * 1.45f).sp,
                color = palette.text,
            ),
            cursorBrush = SolidColor(palette.focus),
            modifier = Modifier
                .fillMaxWidth()
                .semantics { contentDescription = "Message" },
        )
    }
}

private fun String.unixLines(): String = replace("\r\n", "\n").replace("\r", "\n")

@Composable
private fun MicButton(voice: VoiceState, thread: Long, controller: BattlecruiserController) {
    val palette = BattlecruiserTheme.palette
    val haptics = LocalHapticFeedback.current
    val context = LocalContext.current
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) controller.toggleVoice(thread)
    }
    val here = voice.threadId == thread
    val listening = here && voice.phase == VoicePhase.Listening
    // One that is being written down for another thread would be lost.
    val elsewhere = !here && voice.active
    ComposerButton(
        icon = if (listening) Icons.Rounded.Stop else Icons.Rounded.Mic,
        label = when {
            listening -> "Stop dictation"
            elsewhere -> "Dictate, still writing down for another thread"
            else -> "Dictate"
        },
        enabled = listening || !voice.active,
        ink = when {
            listening -> palette.fault
            voice.active -> palette.text3
            else -> palette.text2
        },
        ground = if (listening) palette.faultGround else Color.Transparent,
        onClick = {
            val granted = ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) ==
                PackageManager.PERMISSION_GRANTED
            when {
                listening -> controller.stopVoice()
                granted -> {
                    haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    controller.toggleVoice(thread)
                }
                else -> ask.launch(Manifest.permission.RECORD_AUDIO)
            }
        },
    )
}

/** The finger gets all of it. What is drawn is a little smaller. */
@Composable
private fun ComposerButton(
    icon: ImageVector,
    label: String,
    enabled: Boolean,
    ink: Color,
    ground: Color,
    onClick: () -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    Box(
        modifier = Modifier
            .size(Touch)
            .clickable(source, indication = null, enabled = enabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(38.dp)
                .clip(RoundedCornerShape(11.dp))
                .background(ground)
                .indication(source, ripple()),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = label, tint = ink, modifier = Modifier.size(20.dp))
        }
    }
}

@Composable
private fun ReplyChip(
    text: String,
    ink: Color,
    ground: Color,
    line: Color,
    onClick: () -> Unit,
    onLongClick: (() -> Unit)? = null,
    onDismiss: (() -> Unit)? = null,
) {
    val source = remember { MutableInteractionSource() }
    val shape = CircleShape
    Box(contentAlignment = Alignment.CenterStart) {
        Box(
            Modifier
                .matchParentSize()
                .padding(vertical = 5.dp)
                .clip(shape)
                .background(ground)
                .border(1.dp, line, shape)
                .indication(source, ripple()),
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(
                modifier = Modifier
                    .combinedClickable(
                        interactionSource = source,
                        indication = null,
                        role = Role.Button,
                        onLongClickLabel = "Put it in the field".takeIf { onLongClick != null },
                        onLongClick = onLongClick,
                        onClick = onClick,
                    )
                    .heightIn(min = Touch)
                    .widthIn(min = Touch)
                    .padding(start = 14.dp, end = if (onDismiss == null) 14.dp else 2.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = text,
                    color = ink,
                    fontSize = 13.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.widthIn(max = 260.dp),
                )
            }
            if (onDismiss != null) BarButton(Icons.Rounded.Close, "Dismiss suggestion", onDismiss, tint = ink)
        }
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
            .heightIn(min = 32.dp)
            .padding(start = 4.dp),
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
                style = TabularNumbers,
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
            WordButton("Stop", palette.text, onStop, outlined = true)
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
            .background(if (voice.phase == VoicePhase.Failed) palette.faultGround else palette.well)
            .heightIn(min = Touch)
            .padding(start = 14.dp, end = 4.dp),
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
                            style = TabularNumbers,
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
                WordButton("Cancel", palette.text2, onCancel)
                WordButton("Done", palette.primary, onStop)
            }
            VoicePhase.Writing -> {
                Text(
                    text = "Writing it down…",
                    color = palette.working,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                    modifier = Modifier.weight(1f),
                )
                WordButton("Cancel", palette.text2, onCancel)
            }
            VoicePhase.Failed -> {
                Text(
                    text = voice.error,
                    color = palette.fault,
                    fontSize = 12.sp,
                    modifier = Modifier.weight(1f),
                )
                if (voice.hasRetryAudio) {
                    WordButton("Try again", palette.primary, onRetry)
                }
                WordButton("Close", palette.text2, onCancel)
            }
            VoicePhase.Idle -> {}
        }
    }
}

@Composable
private fun WordButton(text: String, ink: Color, onClick: () -> Unit, outlined: Boolean = false) {
    val source = remember { MutableInteractionSource() }
    val shape = RoundedCornerShape(10.dp)
    Box(
        modifier = Modifier
            .clickable(source, indication = null, role = Role.Button, onClick = onClick)
            .heightIn(min = Touch)
            .widthIn(min = Touch),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .clip(shape)
                .then(
                    if (outlined) Modifier.border(1.dp, BattlecruiserTheme.palette.edge, shape) else Modifier,
                )
                .indication(source, ripple())
                .padding(horizontal = if (outlined) 14.dp else 10.dp, vertical = 7.dp),
        ) {
            Text(text, color = ink, fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium, maxLines = 1)
        }
    }
}
