package com.takitanilabs.battlecruiser.ui.components

import android.os.SystemClock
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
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
import androidx.compose.runtime.getValue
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
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.model.RowsBuilder
import com.takitanilabs.battlecruiser.proto.Answer
import com.takitanilabs.battlecruiser.proto.Ask
import com.takitanilabs.battlecruiser.proto.OpenAsk
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.JetBrainsMonoFontFamily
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

    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(bottom = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 380.dp)
                .clip(RoundedCornerShape(12.dp))
                .background(palette.panel)
                .border(1.dp, palette.line, RoundedCornerShape(12.dp))
                .verticalScroll(rememberScrollState())
                .padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            when (val ask = first.ask) {
                is Ask.Approval -> {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        StatusMark(MarkKind.Approval, size = 16.dp)
                        Text(
                            text = RowsBuilder.visible(ask.title),
                            color = palette.ask,
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 15.sp,
                        )
                    }
                    if (ask.reason.isNotBlank()) {
                        Text(
                            text = RowsBuilder.visible(ask.reason),
                            color = palette.text,
                            fontSize = 14.sp,
                            lineHeight = 20.sp,
                        )
                    }
                    if (ask.subject.isNotBlank()) {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(8.dp))
                                .background(palette.well)
                                .border(1.dp, palette.line, RoundedCornerShape(8.dp))
                                .horizontalScroll(rememberScrollState())
                                .padding(10.dp),
                        ) {
                            Text(
                                text = RowsBuilder.visible(ask.subject),
                                fontFamily = JetBrainsMonoFontFamily,
                                fontSize = 13.sp,
                                lineHeight = 19.sp,
                                color = palette.text,
                            )
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        OutlinedButton(
                            onClick = { guardedClick { submit(Answer.Deny) } },
                            enabled = !busy,
                            modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                            shape = RoundedCornerShape(8.dp),
                        ) {
                            Text("Deny", color = palette.text)
                        }
                        Button(
                            onClick = { guardedClick { submit(Answer.Allow) } },
                            enabled = !busy,
                            modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                            shape = RoundedCornerShape(8.dp),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = palette.primary,
                                contentColor = palette.onPrimary,
                            ),
                        ) {
                            Text("Allow")
                        }
                    }
                }
                is Ask.Questions -> {
                    val questions = ask.questions
                    var step by remember(first.id) { mutableIntStateOf(0) }
                    val picksByStep = remember(first.id) {
                        List(questions.size) { mutableStateListOf<String>() }
                    }
                    val ownByStep = remember(first.id) {
                        mutableStateListOf<String>().apply { repeat(questions.size) { add("") } }
                    }

                    val q = questions.getOrNull(step)
                    if (q == null) {
                        OutlinedButton(
                            onClick = { guardedClick { submit(Answer.Deny) } },
                            enabled = !busy,
                            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                            shape = RoundedCornerShape(8.dp),
                        ) {
                            Text("Don't answer", color = palette.text)
                        }
                    } else {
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

                        if (questions.size > 1) {
                            Text(
                                text = "Question ${step + 1} of ${questions.size}",
                                fontSize = 12.sp,
                                color = palette.text3,
                            )
                        }
                        if (q.header.isNotBlank()) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                StatusMark(MarkKind.Question, size = 16.dp)
                                Text(
                                    text = q.header,
                                    color = palette.ask,
                                    fontWeight = FontWeight.SemiBold,
                                    fontSize = 15.sp,
                                )
                            }
                        }
                        Text(
                            text = q.text,
                            color = palette.text,
                            fontSize = 14.sp,
                            lineHeight = 20.sp,
                        )

                        for (choice in q.choices) {
                            val selected = choice.label in picks
                            var previewOpen by remember(first.id, step, choice.label) { mutableStateOf(false) }
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(8.dp))
                                    .background(if (selected) palette.selected else palette.display)
                                    .border(
                                        1.dp,
                                        if (selected) palette.focus else palette.line,
                                        RoundedCornerShape(8.dp),
                                    ),
                            ) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable(enabled = !busy) {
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
                                        .padding(horizontal = 12.dp, vertical = 10.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    Icon(
                                        imageVector = when {
                                            q.multi && selected -> Icons.Rounded.CheckBox
                                            q.multi -> Icons.Rounded.CheckBoxOutlineBlank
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
                                        )
                                        if (choice.text.isNotBlank()) {
                                            Text(
                                                text = choice.text,
                                                color = palette.text2,
                                                fontSize = 13.sp,
                                                lineHeight = 18.sp,
                                            )
                                        }
                                    }
                                }
                                if (!choice.preview.isNullOrBlank()) {
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .clickable { previewOpen = !previewOpen }
                                            .padding(horizontal = 12.dp, vertical = 6.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        Icon(
                                            imageVector = if (previewOpen) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                                            contentDescription = null,
                                            tint = palette.text3,
                                            modifier = Modifier.size(16.dp),
                                        )
                                        Spacer(Modifier.width(4.dp))
                                        Text("Preview", fontSize = 12.sp, color = palette.text2)
                                    }
                                    if (previewOpen) {
                                        Box(
                                            modifier = Modifier
                                                .fillMaxWidth()
                                                .background(palette.well)
                                                .horizontalScroll(rememberScrollState())
                                                .padding(8.dp),
                                        ) {
                                            Text(
                                                text = choice.preview,
                                                fontFamily = JetBrainsMonoFontFamily,
                                                fontSize = 12.sp,
                                                color = palette.text,
                                            )
                                        }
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
                                modifier = Modifier.fillMaxWidth(),
                                maxLines = 4,
                                shape = RoundedCornerShape(8.dp),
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

                        val canContinue = !busy && effectiveFor(step).isNotEmpty()
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            OutlinedButton(
                                onClick = { guardedClick { submit(Answer.Deny) } },
                                enabled = !busy,
                                modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                                shape = RoundedCornerShape(8.dp),
                            ) {
                                Text("Don't answer", color = palette.text, maxLines = 1)
                            }
                            if (step > 0) {
                                OutlinedButton(
                                    onClick = { guardedClick { go(-1) } },
                                    enabled = !busy,
                                    modifier = Modifier.heightIn(min = 48.dp),
                                    shape = RoundedCornerShape(8.dp),
                                ) {
                                    Text("Back", color = palette.text)
                                }
                            }
                            Button(
                                onClick = { guardedClick { go(1) } },
                                enabled = canContinue,
                                modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                                shape = RoundedCornerShape(8.dp),
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = palette.primary,
                                    contentColor = palette.onPrimary,
                                ),
                            ) {
                                Text(if (isLast) "Answer" else "Next")
                            }
                        }
                    }
                }
                is Ask.Unknown -> {
                    Text(RowsBuilder.unknownLabel(ask.name), color = palette.text)
                    Text("Answer it on the computer.", color = palette.text2, fontSize = 13.sp)
                }
            }

            if (!error.isNullOrBlank()) {
                Text(error.orEmpty(), color = palette.fault, fontSize = 13.sp)
            }
        }

        if (othersCount > 0) {
            Text(
                text = "$othersCount more after this",
                color = palette.text2,
                fontSize = 12.sp,
                modifier = Modifier.align(Alignment.CenterHorizontally),
            )
        }
    }
}
