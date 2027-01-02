package com.takitanilabs.battlecruiser.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.data.QueuedLink
import com.takitanilabs.battlecruiser.ui.components.AppSheet
import com.takitanilabs.battlecruiser.ui.components.Touch
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.InterFontFamily
import com.takitanilabs.battlecruiser.ui.theme.JetBrainsMonoFontFamily

/** The links that the computer refused. They stay on the phone until it takes them or the person throws them away. */
@Composable
fun UnsavedLinksSheet(
    links: List<QueuedLink>,
    projectName: (Long) -> String?,
    request: Request,
    onRetry: suspend () -> String?,
    onDiscard: (QueuedLink) -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    var asked by remember { mutableStateOf<QueuedLink?>(null) }
    AppSheet(title = "Links not saved", onDismiss = onDismiss) { sheet ->
        LaunchedEffect(links.isEmpty()) { if (links.isEmpty()) sheet.close() }
        LazyColumn(
            modifier = Modifier.fillMaxWidth(),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            item {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(
                        text = "They stay on this phone. The app tries again when it connects and when Links is turned on again.",
                        color = palette.text2,
                        fontSize = 14.sp,
                        lineHeight = 20.sp,
                    )
                    Button(
                        onClick = { request.start(onRetry) },
                        enabled = !request.running,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = palette.primary,
                            contentColor = palette.onPrimary,
                        ),
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.fillMaxWidth().heightIn(min = Touch),
                    ) {
                        Text(if (request.running) "Trying…" else "Try again", fontWeight = FontWeight.SemiBold)
                    }
                    request.error?.let {
                        Text(
                            text = it,
                            color = palette.fault,
                            fontSize = 14.sp,
                            lineHeight = 20.sp,
                            modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                        )
                    }
                }
            }
            items(links) { link -> UnsavedLink(link, link.project?.let(projectName)) { asked = link } }
            item { Column(Modifier.navigationBarsPadding()) {} }
        }
    }
    asked?.let { link ->
        DiscardDialog(
            link = link,
            onDiscard = {
                asked = null
                onDiscard(link)
            },
            onKeep = { asked = null },
        )
    }
}

@Composable
private fun UnsavedLink(link: QueuedLink, project: String?, onDiscard: () -> Unit) {
    val palette = BattlecruiserTheme.palette
    val shape = RoundedCornerShape(12.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(palette.well)
            .border(1.dp, palette.line, shape)
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        SelectionContainer {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                link.title?.let {
                    Text(it, color = palette.text, fontSize = 15.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold)
                }
                Text(link.url, color = palette.link, fontSize = 13.sp, lineHeight = 18.sp, fontFamily = JetBrainsMonoFontFamily)
                link.note?.let { Text(it, color = palette.text, fontSize = 13.sp, lineHeight = 18.sp) }
            }
        }
        project?.let { Text("For $it", color = palette.text3, fontSize = 12.sp) }
        Text(link.refused.orEmpty(), color = palette.fault, fontSize = 13.sp, lineHeight = 18.sp)
        OutlinedButton(
            onClick = onDiscard,
            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
            shape = RoundedCornerShape(8.dp),
            modifier = Modifier.align(Alignment.End).heightIn(min = Touch),
        ) {
            Text("Discard", color = palette.text, fontSize = 13.sp, fontWeight = FontWeight.Medium)
        }
    }
}

/** Nothing else has the link, so one stray tap is not enough. */
@Composable
private fun DiscardDialog(link: QueuedLink, onDiscard: () -> Unit, onKeep: () -> Unit) {
    val palette = BattlecruiserTheme.palette
    AlertDialog(
        onDismissRequest = onKeep,
        containerColor = palette.raised,
        shape = RoundedCornerShape(20.dp),
        title = {
            Text(
                text = "Discard this link?",
                color = palette.text,
                fontFamily = InterFontFamily,
                fontSize = 18.sp,
                fontWeight = FontWeight.SemiBold,
            )
        },
        text = { Text(link.title ?: link.url, color = palette.text2, fontSize = 15.sp, lineHeight = 22.sp) },
        confirmButton = {
            TextButton(onClick = onDiscard, modifier = Modifier.heightIn(min = Touch)) {
                Text("Discard", color = palette.fault, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            }
        },
        dismissButton = {
            TextButton(onClick = onKeep, modifier = Modifier.heightIn(min = Touch)) {
                Text("Keep it", color = palette.text, fontSize = 15.sp)
            }
        },
    )
}
