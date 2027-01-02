package com.takitanilabs.battlecruiser.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.ui.theme.AgentIcons
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme

/** State, project, account and branch in one line. What does not fit is cut from the end of that list. */
@Composable
fun ThreadMeta(
    thread: ThreadInfo,
    word: String,
    mark: MarkKind,
    projectName: String?,
    account: String,
    engine: String,
    modifier: Modifier = Modifier,
) {
    val palette = BattlecruiserTheme.palette
    Pieces(modifier) {
        if (word.isNotEmpty()) MetaText(word, palette.colorForMark(mark), FontWeight.Medium)
        if (projectName != null) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                ProjectSwatch(thread.project)
                MetaText(projectName, palette.text2)
            }
        }
        if (account.isNotEmpty()) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                AgentIcons.forEngine(engine)?.let {
                    Icon(it, contentDescription = null, tint = palette.agentTint(engine), modifier = Modifier.size(12.dp))
                }
                MetaText(account, palette.text2)
            }
        }
        thread.branch?.let { MetaText(it, palette.text3) }
    }
}

@Composable
private fun MetaText(text: String, color: Color, weight: FontWeight = FontWeight.Normal) {
    Text(
        text = text,
        color = color,
        fontSize = 12.sp,
        lineHeight = 16.sp,
        fontWeight = weight,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

/** Each piece keeps its width as long as the ones after it still get [Least], and one that gets less is left out. */
@Composable
private fun Pieces(modifier: Modifier, content: @Composable () -> Unit) {
    Layout(content, modifier) { pieces, constraints ->
        val gap = 10.dp.roundToPx()
        val least = Least.roundToPx()
        val wants = pieces.map { it.maxIntrinsicWidth(Constraints.Infinity) }
        var left = constraints.maxWidth
        val placed = pieces.mapIndexedNotNull { at, piece ->
            val later = (at + 1 until wants.size).sumOf { minOf(wants[it], least) + gap }
            val room = (left - later).coerceAtLeast(minOf(left, 2 * least))
            val width = minOf(wants[at], room)
            if (at > 0 && width < minOf(wants[at], least / 2)) return@mapIndexedNotNull null
            left = (left - width - gap).coerceAtLeast(0)
            piece.measure(Constraints(maxWidth = width.coerceAtLeast(0)))
        }
        val height = placed.maxOfOrNull { it.height } ?: 0
        layout(constraints.maxWidth, height) {
            var x = 0
            for (piece in placed) {
                piece.placeRelative(x, (height - piece.height) / 2)
                x += piece.width + gap
            }
        }
    }
}

private val Least = 56.dp
