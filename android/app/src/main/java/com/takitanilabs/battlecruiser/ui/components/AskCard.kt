package com.takitanilabs.battlecruiser.ui.components

import android.os.SystemClock
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckBox
import androidx.compose.material.icons.rounded.CheckBoxOutlineBlank
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.RadioButtonChecked
import androidx.compose.material.icons.rounded.RadioButtonUnchecked
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.model.RowsBuilder
import com.takitanilabs.battlecruiser.proto.Answer
import com.takitanilabs.battlecruiser.proto.Ask
import com.takitanilabs.battlecruiser.proto.Choice
import com.takitanilabs.battlecruiser.proto.OpenAsk
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.JetBrainsMonoFontFamily
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Interactive Approval and multi-step Question card matching `crates/bc-daemon/src/phone/page/ask.js`.
 * Includes the 400ms accidental-tap guard and hidden Unicode escaping for approvals.
 */
@Composable
fun AskCard(
    asks: List<OpenAsk>,
    onAnswer: suspend (askId: Long, answer: Answer) -> String?,
    modifier: Modifier = Modifier,
) {
    val first = asks.firstOrNull() ?: return
    val othersCount = asks.size - 1
    val palette = BattlecruiserTheme.palette
    val haptics = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()

    var busy by remember(first.id) { mutableStateOf(false) }
    var error by remember(first.id) { mutableStateOf<String?>(null) }
    var shownAt by remember(first.id) { mutableLongStateOf(SystemClock.elapsedRealtime()) }

    fun guardedClick(action: () -> Unit) {
        if (busy) return
        if (SystemClock.elapsedRealtime() - shownAt < 400L) return
        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
        action()
    }

    fun submit(answer: Answer) {
        scope.launch {
            busy = true
            error = null
            val err = onAnswer(first.id, answer)
            busy = false
            error = err
        }
    }

    when (val ask = first.ask) {
        is Ask.Approval -> AskFrame(
            modifier = modifier,
            error = error,
            head = { AskHead(MarkKind.Approval, RowsBuilder.visible(ask.title), "", othersCount) },
            text = {
                if (ask.reason.isNotBlank()) {
                    Text(
                        text = RowsBuilder.visible(ask.reason),
                        color = palette.text,
                        fontSize = 14.sp,
                        lineHeight = 20.sp,
                    )
                }
                if (ask.subject.isNotBlank()) Mono(RowsBuilder.visible(ask.subject), 13)
            },
            answers = {
                PlainAnswer("Deny", !busy, Modifier.weight(1f)) { guardedClick { submit(Answer.Deny) } }
                MainAnswer("Allow", !busy, Modifier.weight(1f)) { guardedClick { submit(Answer.Allow) } }
            },
        )
        is Ask.Questions -> {
            val questions = ask.questions
            var step by remember(first.id) { mutableIntStateOf(0) }
            val picksByStep = remember(first.id) { List(questions.size) { mutableStateListOf<String>() } }
            val ownByStep = remember(first.id) {
                mutableStateListOf<String>().apply { repeat(questions.size) { add("") } }
            }

            val q = questions.getOrNull(step)
            if (q == null) {
                AskFrame(
                    modifier = modifier,
                    error = error,
                    head = { AskHead(MarkKind.Question, "Question", "", othersCount) },
                    answers = {
                        PlainAnswer("Don't answer", !busy, Modifier.weight(1f)) { guardedClick { submit(Answer.Deny) } }
                    },
                )
                return
            }
            val isLast = step == questions.lastIndex
            val picks = picksByStep[step]
            val own = ownByStep[step]

            fun effectiveFor(index: Int): List<String> {
                val question = questions[index]
                val p = picksByStep[index].toList()
                val custom = ownByStep[index].trim()
                return if (custom.isNotEmpty()) {
                    if (question.multi) p + custom else listOf(custom)
                } else {
                    p
                }
            }

            fun go(delta: Int) {
                if (delta > 0 && isLast) {
                    submit(Answer.Choices(questions.indices.map { effectiveFor(it) }))
                } else {
                    step = (step + delta).coerceIn(0, questions.lastIndex)
                    shownAt = SystemClock.elapsedRealtime()
                }
            }

            key(step) {
                AskFrame(
                    modifier = modifier,
                    error = error,
                    head = {
                        AskHead(
                            mark = MarkKind.Question,
                            title = q.header.ifBlank { "Question" },
                            place = if (questions.size > 1) "${step + 1} of ${questions.size}" else "",
                            others = othersCount,
                        )
                    },
                    text = {
                        Text(text = q.text, color = palette.text, fontSize = 14.sp, lineHeight = 20.sp)
                        for (choice in q.choices) {
                            val selected = choice.label in picks
                            ChoiceRow(choice, selected, q.multi, !busy) {
                                guardedClick {
                                    if (q.multi) {
                                        if (selected) picks.remove(choice.label) else picks.add(choice.label)
                                    } else {
                                        picks.clear()
                                        picks.add(choice.label)
                                        ownByStep[step] = ""
                                        go(1)
                                    }
                                }
                            }
                        }
                        if (!q.choicesOnly) {
                            OutlinedTextField(
                                value = own,
                                onValueChange = { ownByStep[step] = it },
                                placeholder = {
                                    Text(
                                        if (q.choices.isNotEmpty()) "Something else" else "Your answer",
                                        color = palette.text3,
                                    )
                                },
                                modifier = Modifier.fillMaxWidth().inViewWhileTyping(),
                                maxLines = 4,
                                shape = RoundedCornerShape(12.dp),
                                colors = OutlinedTextFieldDefaults.colors(
                                    focusedContainerColor = palette.display,
                                    unfocusedContainerColor = palette.display,
                                    focusedBorderColor = palette.focus,
                                    unfocusedBorderColor = palette.line,
                                    focusedTextColor = palette.text,
                                    unfocusedTextColor = palette.text,
                                ),
                            )
                        }
                    },
                    answers = {
                        PlainAnswer("Don't answer", !busy, Modifier.weight(1f)) { guardedClick { submit(Answer.Deny) } }
                        if (step > 0) PlainAnswer("Back", !busy, Modifier) { guardedClick { go(-1) } }
                        MainAnswer(
                            text = if (isLast) "Answer" else "Next",
                            enabled = !busy && effectiveFor(step).isNotEmpty(),
                            modifier = Modifier.weight(1f),
                        ) { guardedClick { go(1) } }
                    },
                )
            }
        }
        is Ask.Unknown -> AskFrame(
            modifier = modifier,
            error = error,
            head = { AskHead(MarkKind.Question, RowsBuilder.unknownLabel(ask.name), "", othersCount) },
            text = { Text("Answer it on the computer.", color = palette.text2, fontSize = 14.sp) },
        )
    }
}

/**
 * What is asked scrolls between its head and the answers, which stay in reach. Where that leaves too little room to read,
 * the card scrolls as a whole.
 */
@Composable
private fun AskFrame(
    error: String?,
    head: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    text: @Composable ColumnScope.() -> Unit = {},
    answers: (@Composable RowScope.() -> Unit)? = null,
) {
    val palette = BattlecruiserTheme.palette
    val shape = RoundedCornerShape(16.dp)
    val gap = Arrangement.spacedBy(8.dp)
    BoxWithConstraints(
        modifier
            .fillMaxWidth()
            .clip(shape)
            .background(palette.panel)
            .border(1.dp, palette.ask.copy(alpha = 0.6f), shape),
    ) {
        val room = constraints.maxHeight
        Layout(
            contents = listOf(
                { Box(Modifier.padding(top = 12.dp, bottom = 8.dp)) { head() } },
                { Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()), verticalArrangement = gap, content = text) },
                {
                    Column(Modifier.padding(top = 8.dp, bottom = 10.dp), verticalArrangement = gap) {
                        if (answers != null) Row(Modifier.fillMaxWidth(), horizontalArrangement = gap, content = answers)
                        if (!error.isNullOrBlank()) Text(error, color = palette.fault, fontSize = 13.sp, lineHeight = 18.sp)
                    }
                },
            ),
            modifier = Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 14.dp),
        ) { (above, middle, below), constraints ->
            val wide = constraints.copy(minHeight = 0)
            val tops = above.map { it.measure(wide) }
            val feet = below.map { it.measure(wide) }
            val left = room - (tops + feet).sumOf { it.height }
            val texts = middle.map {
                val whole = it.maxIntrinsicHeight(constraints.maxWidth)
                // The answers would be far below a long text, so that one gets by with fewer lines at a time.
                val lines = if (whole > room * 3) 2 else 5
                it.measure(wide.copy(maxHeight = if (left >= minOf(whole, 20.sp.roundToPx() * lines)) left else whole))
            }
            val parts = tops + texts + feet
            layout(constraints.maxWidth, parts.sumOf { it.height }) {
                var y = 0
                for (part in parts) {
                    part.place(0, y)
                    y += part.height
                }
            }
        }
    }
}

/** The card may scroll in another way once the keyboard is there, so the field asks to be seen after that. */
@Composable
private fun Modifier.inViewWhileTyping(): Modifier {
    val view = remember { BringIntoViewRequester() }
    var typing by remember { mutableStateOf(false) }
    val keyboard = WindowInsets.ime.getBottom(LocalDensity.current)
    LaunchedEffect(typing, keyboard) {
        if (!typing || keyboard == 0) return@LaunchedEffect
        // Every step of the keyboard starts this again, so it is the last one that counts.
        delay(50L)
        view.bringIntoView()
    }
    return bringIntoViewRequester(view).onFocusChanged { typing = it.isFocused }
}

@Composable
private fun AskHead(mark: MarkKind, title: String, place: String, others: Int) {
    val palette = BattlecruiserTheme.palette
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        StatusMark(mark, size = 16.dp)
        Text(
            text = title,
            color = palette.ask,
            fontWeight = FontWeight.SemiBold,
            fontSize = 15.sp,
            lineHeight = 20.sp,
            modifier = Modifier.weight(1f),
        )
        val more = listOfNotNull(place.ifEmpty { null }, if (others > 0) "$others more after this" else null)
        if (more.isNotEmpty()) Text(more.joinToString(", "), color = palette.text2, fontSize = 12.sp)
    }
}

@Composable
private fun Mono(text: String, size: Int) {
    val palette = BattlecruiserTheme.palette
    val shape = RoundedCornerShape(10.dp)
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(palette.well)
            .border(1.dp, palette.line, shape)
            .horizontalScroll(rememberScrollState())
            .padding(10.dp),
    ) {
        Text(
            text = text,
            fontFamily = JetBrainsMonoFontFamily,
            fontSize = size.sp,
            lineHeight = (size * 1.45f).sp,
            color = palette.text,
        )
    }
}

@Composable
private fun ChoiceRow(choice: Choice, selected: Boolean, multi: Boolean, enabled: Boolean, onPick: () -> Unit) {
    val palette = BattlecruiserTheme.palette
    val shape = RoundedCornerShape(12.dp)
    var previewOpen by remember(choice) { mutableStateOf(false) }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(if (selected) palette.selected else palette.display)
            .border(1.dp, if (selected) palette.focus else palette.line, shape),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .selectable(
                    selected = selected,
                    enabled = enabled,
                    role = if (multi) Role.Checkbox else Role.RadioButton,
                    onClick = onPick,
                )
                .heightIn(min = Touch)
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(
                imageVector = when {
                    multi && selected -> Icons.Rounded.CheckBox
                    multi -> Icons.Rounded.CheckBoxOutlineBlank
                    selected -> Icons.Rounded.RadioButtonChecked
                    else -> Icons.Rounded.RadioButtonUnchecked
                },
                contentDescription = null,
                tint = if (selected) palette.primary else palette.text3,
                modifier = Modifier.size(20.dp),
            )
            Column(Modifier.weight(1f)) {
                Text(
                    text = choice.label,
                    color = palette.text,
                    fontWeight = FontWeight.Medium,
                    fontSize = 14.sp,
                    lineHeight = 20.sp,
                )
                if (choice.text.isNotBlank()) {
                    Text(text = choice.text, color = palette.text2, fontSize = 13.sp, lineHeight = 18.sp)
                }
            }
        }
        if (!choice.preview.isNullOrBlank()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable(role = Role.Button) { previewOpen = !previewOpen }
                    .heightIn(min = Touch)
                    .padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Icon(
                    imageVector = if (previewOpen) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                    contentDescription = null,
                    tint = palette.text3,
                    modifier = Modifier.size(16.dp),
                )
                Text("Preview", fontSize = 13.sp, color = palette.text2)
            }
            if (previewOpen) Box(Modifier.padding(8.dp)) { Mono(choice.preview, 12) }
        }
    }
}

@Composable
private fun PlainAnswer(text: String, enabled: Boolean, modifier: Modifier, onClick: () -> Unit) {
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.heightIn(min = Touch),
        shape = RoundedCornerShape(12.dp),
        contentPadding = PaddingValues(horizontal = 12.dp),
    ) {
        Text(text, color = BattlecruiserTheme.palette.text, textAlign = TextAlign.Center)
    }
}

@Composable
private fun MainAnswer(text: String, enabled: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val palette = BattlecruiserTheme.palette
    Button(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.heightIn(min = Touch),
        shape = RoundedCornerShape(12.dp),
        colors = ButtonDefaults.buttonColors(containerColor = palette.primary, contentColor = palette.onPrimary),
    ) {
        Text(text)
    }
}
