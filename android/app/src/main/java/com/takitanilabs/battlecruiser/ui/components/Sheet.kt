package com.takitanilabs.battlecruiser.ui.components

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/** What a sheet can do with itself. */
class SheetControl(private val hide: () -> Unit, private val expand: () -> Unit) {
    fun close() = hide()
    fun grow() = expand()
}

/** Every sheet of the app. It closes with its button, the Back gesture, a drag and a tap outside. */
@Composable
fun AppSheet(
    title: String,
    onDismiss: () -> Unit,
    trailing: @Composable () -> Unit = {},
    content: @Composable ColumnScope.(SheetControl) -> Unit,
) = AppSheet(
    onDismiss = onDismiss,
    head = {
        Text(
            text = title,
            color = BattlecruiserTheme.palette.text,
            fontSize = 18.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.semantics { heading() },
        )
        trailing()
    },
    content = content,
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AppSheet(
    onDismiss: () -> Unit,
    head: @Composable RowScope.() -> Unit,
    content: @Composable ColumnScope.(SheetControl) -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val scope = rememberCoroutineScope()
    val state = rememberBottomSheetState(initialValue = SheetValue.Hidden)
    val control = SheetControl(
        hide = { scope.launch { state.hide() }.invokeOnCompletion { onDismiss() } },
        expand = { scope.launch { state.expand() } },
    )
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = state,
        shape = RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp),
        containerColor = palette.sidebar,
        contentColor = palette.text,
        tonalElevation = 0.dp,
        dragHandle = {
            Box(
                Modifier
                    .fillMaxWidth()
                    .padding(top = 8.dp, bottom = 4.dp)
                    .semantics { contentDescription = "Drag handle" },
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(32.dp, 4.dp).clip(CircleShape).background(palette.edge))
            }
        },
    ) {
        // By itself it would only shrink to half its height first.
        BackHandler(enabled = state.hasPartiallyExpandedState && state.currentValue == SheetValue.Expanded) {
            control.close()
        }
        Column(Modifier.fillMaxWidth()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = Touch)
                    .padding(start = 16.dp, end = 8.dp),
                verticalAlignment = Alignment.Top,
            ) {
                Row(
                    modifier = Modifier.weight(1f).heightIn(min = Touch),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    content = head,
                )
                BarButton(Icons.Rounded.Close, "Dismiss", onClick = control::close)
            }
            content(control)
        }
    }
}

/** For what stands at the bottom of a sheet. It stays in view while the sheet is half open and reaches below the screen. */
@Composable
fun Modifier.inSight(): Modifier {
    val covered = WindowInsets.navigationBars.union(WindowInsets.ime)
    return layout { measurable, constraints ->
        val placeable = measurable.measure(constraints)
        layout(placeable.width, placeable.height) {
            val end = coordinates?.let { it.positionInRoot().y + placeable.height - it.findRootCoordinates().size.height } ?: 0f
            val hidden = end + covered.getBottom(this@layout)
            placeable.place(0, -hidden.coerceAtLeast(0f).roundToInt())
        }
    }
}
