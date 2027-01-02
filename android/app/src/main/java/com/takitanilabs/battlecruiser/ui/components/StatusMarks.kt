package com.takitanilabs.battlecruiser.ui.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserPalette
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme

fun BattlecruiserPalette.colorForMark(kind: MarkKind): Color = when (kind) {
    MarkKind.Approval, MarkKind.Question -> ask
    MarkKind.Working -> working
    MarkKind.Background -> background
    MarkKind.Done -> done
    MarkKind.Limit -> limit
    MarkKind.Failed -> fault
    MarkKind.Snoozed, MarkKind.Closed -> text2
    MarkKind.None -> text3
}

/**
 * Crisp custom-drawn Battlecruiser status marks matching the desktop and phone design system.
 * Zero continuous repaints when idle.
 */
@Composable
fun StatusMark(
    kind: MarkKind,
    modifier: Modifier = Modifier,
    size: Dp = 14.dp,
    tint: Color = BattlecruiserTheme.palette.colorForMark(kind),
) {
    if (kind == MarkKind.None) return
    Canvas(modifier = modifier.size(size)) {
        val w = this.size.width
        val h = this.size.height
        val stroke = (w * 0.14f).coerceAtLeast(1.5f)
        when (kind) {
            MarkKind.Done -> {
                drawCircle(color = tint, radius = w * 0.30f)
            }
            MarkKind.Background -> {
                drawCircle(
                    color = tint,
                    radius = w * 0.30f,
                    style = Stroke(width = stroke),
                )
            }
            MarkKind.Working -> {
                drawCircle(
                    color = tint,
                    radius = w * 0.36f,
                    style = Stroke(width = stroke * 1.2f),
                )
            }
            MarkKind.Limit -> {
                val barW = (w * 0.16f).coerceAtLeast(2f)
                val barH = h * 0.56f
                val top = (h - barH) / 2f
                drawRect(color = tint, topLeft = Offset(w * 0.24f, top), size = Size(barW, barH))
                drawRect(color = tint, topLeft = Offset(w * 0.60f, top), size = Size(barW, barH))
            }
            MarkKind.Failed -> {
                val pad = w * 0.24f
                drawLine(
                    color = tint,
                    start = Offset(pad, pad),
                    end = Offset(w - pad, h - pad),
                    strokeWidth = stroke * 1.2f,
                    cap = StrokeCap.Round,
                )
                drawLine(
                    color = tint,
                    start = Offset(w - pad, pad),
                    end = Offset(pad, h - pad),
                    strokeWidth = stroke * 1.2f,
                    cap = StrokeCap.Round,
                )
            }
            MarkKind.Approval -> {
                val shield = Path().apply {
                    moveTo(w * 0.50f, h * 0.08f)
                    lineTo(w * 0.86f, h * 0.22f)
                    lineTo(w * 0.86f, h * 0.52f)
                    quadraticTo(w * 0.86f, h * 0.82f, w * 0.50f, h * 0.94f)
                    quadraticTo(w * 0.14f, h * 0.82f, w * 0.14f, h * 0.52f)
                    lineTo(w * 0.14f, h * 0.22f)
                    close()
                }
                drawPath(shield, color = tint, style = Stroke(width = stroke, join = StrokeJoin.Round))
                val check = Path().apply {
                    moveTo(w * 0.34f, h * 0.50f)
                    lineTo(w * 0.46f, h * 0.63f)
                    lineTo(w * 0.68f, h * 0.38f)
                }
                drawPath(
                    check,
                    color = tint,
                    style = Stroke(width = stroke, cap = StrokeCap.Round, join = StrokeJoin.Round),
                )
            }
            MarkKind.Question -> {
                drawCircle(color = tint, radius = w * 0.44f, style = Stroke(width = stroke))
                val q = Path().apply {
                    moveTo(w * 0.38f, h * 0.36f)
                    cubicTo(w * 0.38f, h * 0.24f, w * 0.62f, h * 0.24f, w * 0.62f, h * 0.37f)
                    cubicTo(w * 0.62f, h * 0.46f, w * 0.50f, h * 0.48f, w * 0.50f, h * 0.58f)
                }
                drawPath(q, color = tint, style = Stroke(width = stroke, cap = StrokeCap.Round))
                drawCircle(color = tint, radius = stroke * 0.65f, center = Offset(w * 0.50f, h * 0.72f))
            }
            MarkKind.Snoozed -> {
                val moon = Path().apply {
                    moveTo(w * 0.52f, h * 0.12f)
                    cubicTo(w * 0.40f, h * 0.36f, w * 0.62f, h * 0.62f, w * 0.88f, h * 0.50f)
                    cubicTo(w * 0.84f, h * 0.78f, w * 0.62f, h * 0.90f, w * 0.46f, h * 0.88f)
                    cubicTo(w * 0.22f, h * 0.84f, w * 0.10f, h * 0.66f, w * 0.12f, h * 0.48f)
                    cubicTo(w * 0.14f, h * 0.26f, w * 0.32f, h * 0.12f, w * 0.52f, h * 0.12f)
                    close()
                }
                drawPath(moon, color = tint, style = Stroke(width = stroke, join = StrokeJoin.Round))
            }
            MarkKind.Closed -> {
                drawRoundRect(
                    color = tint,
                    topLeft = Offset(w * 0.16f, h * 0.16f),
                    size = Size(w * 0.68f, h * 0.68f),
                    cornerRadius = CornerRadius(w * 0.14f),
                    style = Stroke(width = stroke),
                )
                drawLine(
                    color = tint,
                    start = Offset(w * 0.34f, h * 0.50f),
                    end = Offset(w * 0.66f, h * 0.50f),
                    strokeWidth = stroke,
                    cap = StrokeCap.Round,
                )
            }
            MarkKind.None -> {}
        }
    }
}
