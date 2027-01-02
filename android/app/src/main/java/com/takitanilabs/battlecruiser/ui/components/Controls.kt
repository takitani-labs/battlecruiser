package com.takitanilabs.battlecruiser.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.model.MarkKind
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.InterFontFamily
import kotlinx.coroutines.delay

/** The smallest thing a finger has to hit. */
val Touch = 48.dp

/** The time for the labels that say how long ago something was. It changes once a minute. */
@Composable
fun rememberMinute(): Long {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(60_000L)
            now = System.currentTimeMillis()
        }
    }
    return now
}

@Composable
fun BarButton(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    tint: Color = BattlecruiserTheme.palette.text2,
) {
    Box(
        modifier = modifier
            .size(Touch)
            .clip(RoundedCornerShape(12.dp))
            .clickable(enabled = enabled, role = Role.Button, onClickLabel = label, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = label,
            tint = if (enabled) tint else BattlecruiserTheme.palette.text3.copy(alpha = 0.5f),
            modifier = Modifier.size(22.dp),
        )
    }
}

/** How many wait for an answer, with the mark that says so without the colour. */
@Composable
fun WaitingCount(count: Int, modifier: Modifier = Modifier) {
    if (count <= 0) return
    val palette = BattlecruiserTheme.palette
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        StatusMark(MarkKind.Question, size = 12.dp)
        Text(
            text = Formatter.count(count),
            color = palette.ask,
            fontSize = 12.sp,
            fontWeight = FontWeight.SemiBold,
            style = TabularNumbers,
            maxLines = 1,
        )
    }
}

val TabularNumbers = TextStyle(fontFeatureSettings = "tnum")

@Composable
fun ProjectSwatch(project: Long, modifier: Modifier = Modifier, size: Dp = 8.dp) {
    Box(
        modifier
            .size(size)
            .clip(RoundedCornerShape(size / 4))
            .background(BattlecruiserTheme.palette.projectTint(project).ink),
    )
}

@Composable
fun SearchField(
    state: TextFieldState,
    hint: String,
    modifier: Modifier = Modifier,
    focus: FocusRequester? = null,
    ground: Color = BattlecruiserTheme.palette.display,
    clears: Boolean = true,
    onFocus: (Boolean) -> Unit = {},
) {
    val palette = BattlecruiserTheme.palette
    val shape = RoundedCornerShape(12.dp)
    val asked = remember { FocusRequester() }
    val requester = focus ?: asked
    Row(
        modifier = modifier
            .heightIn(min = Touch)
            .clip(shape)
            .background(ground)
            .border(1.dp, palette.line, shape)
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = { requester.requestFocus() },
            )
            .padding(start = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(Icons.Rounded.Search, contentDescription = null, tint = palette.text3, modifier = Modifier.size(18.dp))
        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
            if (state.text.isEmpty()) {
                Text(hint, color = palette.text3, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            BasicTextField(
                state = state,
                lineLimits = TextFieldLineLimits.SingleLine,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                textStyle = TextStyle(fontFamily = InterFontFamily, fontSize = 15.sp, color = palette.text),
                cursorBrush = SolidColor(palette.focus),
                modifier = Modifier
                    .fillMaxWidth()
                    .focusRequester(requester)
                    .onFocusChanged { onFocus(it.isFocused) }
                    .semantics { contentDescription = hint },
            )
        }
        if (clears && state.text.isNotEmpty()) {
            BarButton(Icons.Rounded.Close, "Clear search", onClick = { state.clearText() })
        } else {
            Box(Modifier.size(4.dp, Touch))
        }
    }
}

/** What just came on screen glides in from one side. Androids without animations show it at once. */
@Composable
fun Modifier.entering(what: Any?, from: Int): Modifier {
    val progress = remember(what) { Animatable(if (from == 0) 1f else 0f) }
    LaunchedEffect(progress) { progress.animateTo(1f, tween(170, easing = FastOutSlowInEasing)) }
    return graphicsLayer {
        alpha = 0.3f + 0.7f * progress.value
        translationX = from * 28.dp.toPx() * (1f - progress.value)
    }
}

@Composable
fun Badge(text: String, modifier: Modifier = Modifier) {
    val palette = BattlecruiserTheme.palette
    Box(
        modifier
            .heightIn(min = 16.dp)
            .clip(CircleShape)
            .background(palette.primary)
            .padding(horizontal = 5.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = text,
            color = palette.onPrimary,
            fontSize = 10.sp,
            lineHeight = 14.sp,
            fontWeight = FontWeight.SemiBold,
            style = TabularNumbers,
            maxLines = 1,
        )
    }
}
