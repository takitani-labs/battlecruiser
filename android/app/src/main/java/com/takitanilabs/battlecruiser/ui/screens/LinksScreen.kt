package com.takitanilabs.battlecruiser.ui.screens

import android.net.Uri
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.OpenInNew
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.SaveLinkOutcome
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.data.SharedLinkDraft
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.proto.SavedLink
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.InterFontFamily
import com.takitanilabs.battlecruiser.ui.theme.JetBrainsMonoFontFamily
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LinksScreen(
    state: UiState,
    showBackButton: Boolean,
    onBack: () -> Unit,
    onRefresh: () -> Unit,
    onAddLink: () -> Unit,
    onArchiveLink: (Long) -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val uriHandler = LocalUriHandler.current
    val filterState = rememberTextFieldState()
    val query = filterState.text.toString()

    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        onRefresh()
        while (true) {
            delay(60_000L)
            now = System.currentTimeMillis()
        }
    }

    val active = remember(state.savedLinks) {
        state.savedLinks.filter { !it.archived }
    }
    val filtered = remember(active, query, state.projects) {
        val folded = Formatter.fold(query.trim())
        if (folded.isEmpty()) {
            active
        } else {
            active.filter { link ->
                val proj = link.project?.let { state.projects[it]?.name }.orEmpty()
                val hay = Formatter.fold(
                    "${link.title} ${link.author} ${link.summary} ${link.body} ${link.note} $proj ${link.url}",
                )
                Formatter.matches(folded, hay)
            }
        }
    }

    val countText = remember(filtered.size, active.size, query, state.linksLoaded) {
        when {
            query.isNotBlank() -> "${Formatter.count(filtered.size)} of ${Formatter.count(active.size)}"
            active.isNotEmpty() -> Formatter.counted(active.size, "link")
            state.linksLoaded -> "Inbox empty"
            else -> "Loading…"
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.display)
            .statusBarsPadding(),
    ) {
        // Header
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 8.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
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
                Spacer(Modifier.width(8.dp))
            }
            Column(Modifier.weight(1f)) {
                Text(
                    text = "Inbox",
                    color = palette.text,
                    fontSize = 18.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                )
                Text(
                    text = buildString {
                        append(countText)
                        if (state.queuedLinksCount > 0) {
                            append(" · ${state.queuedLinksCount} queued")
                        }
                    },
                    color = palette.text3,
                    fontSize = 12.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Button(
                onClick = onAddLink,
                colors = ButtonDefaults.buttonColors(
                    containerColor = palette.primary,
                    contentColor = palette.onPrimary,
                ),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier.padding(end = 6.dp),
            ) {
                Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(4.dp))
                Text("Add", fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
            }
        }

        HorizontalDivider(color = palette.line)

        if (active.isNotEmpty() || query.isNotEmpty()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = 8.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(palette.well)
                    .border(1.dp, palette.line, RoundedCornerShape(10.dp))
                    .padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Search,
                    contentDescription = null,
                    tint = palette.text3,
                    modifier = Modifier.size(18.dp),
                )
                Box(Modifier.weight(1f)) {
                    if (query.isEmpty()) {
                        Text("Filter links", color = palette.text3, fontSize = 14.sp)
                    }
                    BasicTextField(
                        state = filterState,
                        lineLimits = TextFieldLineLimits.SingleLine,
                        textStyle = TextStyle(
                            color = palette.text,
                            fontSize = 14.sp,
                            fontFamily = InterFontFamily,
                        ),
                        cursorBrush = SolidColor(palette.focus),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                if (query.isNotEmpty()) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "Clear filter",
                        tint = palette.text3,
                        modifier = Modifier
                            .size(18.dp)
                            .clickable { filterState.setTextAndPlaceCursorAtEnd("") },
                    )
                }
            }
        }

        state.linksError?.takeIf { it.isNotBlank() }?.let { err ->
            Text(
                text = err,
                color = palette.fault,
                fontSize = 13.sp,
                modifier = Modifier
                    .fillMaxWidth()
                    .background(palette.faultGround)
                    .padding(horizontal = 14.dp, vertical = 8.dp),
            )
        }

        PullToRefreshBox(
            isRefreshing = state.linksLoading,
            onRefresh = onRefresh,
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth(),
        ) {
            if (filtered.isEmpty()) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(32.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    val emptyText = when {
                        query.isNotBlank() -> "No link matches."
                        state.linksLoaded -> "No links in the inbox yet.\nShare from X or tap Add."
                        else -> "Loading inbox…"
                    }
                    Text(
                        text = emptyText,
                        color = palette.text2,
                        fontSize = 14.sp,
                        textAlign = TextAlign.Center,
                        lineHeight = 20.sp,
                    )
                }
            } else {
                LazyColumn(
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(
                        start = 12.dp,
                        end = 12.dp,
                        top = 6.dp,
                        bottom = 24.dp,
                    ),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    items(filtered, key = { it.id }) { link ->
                        SavedLinkCard(
                            link = link,
                            projectName = link.project?.let { state.projects[it]?.name },
                            now = now,
                            onOpenUrl = { url -> runCatching { uriHandler.openUri(url) } },
                            onArchive = { onArchiveLink(link.id) },
                        )
                    }
                    item { Spacer(Modifier.navigationBarsPadding()) }
                }
            }
        }
    }
}

@Composable
private fun SavedLinkCard(
    link: SavedLink,
    projectName: String?,
    now: Long,
    onOpenUrl: (String) -> Unit,
    onArchive: () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val parsed = remember(link.url) { parseWebUrl(link.url) }
    val host = parsed?.host?.removePrefix("www.").orEmpty()
    val shortUrl = remember(parsed, link.url) {
        if (parsed == null) {
            link.url
        } else {
            val path = parsed.encodedPath?.takeUnless { it == "/" }.orEmpty()
            "$host$path"
        }
    }
    val title = remember(link, shortUrl) {
        link.title.ifBlank { link.author.ifBlank { shortUrl } }
    }
    val srcLabel = when (link.source) {
        "bookmarks" -> "X"
        "phone" -> "Phone"
        else -> "Manual"
    }
    val age = if (link.createdAt > 0L) Formatter.age(now - link.createdAt) else ""
    val meta = remember(srcLabel, host, age) {
        listOf(srcLabel, host, age).filter { it.isNotBlank() }.joinToString(" · ")
    }
    val excerpt = remember(link.body, title) {
        if (link.body.isNotBlank() && link.body != title) link.body.take(220) else ""
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(palette.well)
            .border(1.dp, palette.line, RoundedCornerShape(12.dp))
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = meta,
                color = palette.text3,
                fontSize = 12.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (link.usedIn.isNotEmpty()) {
                Text(
                    text = Formatter.counted(link.usedIn.size, "thread"),
                    color = palette.text3,
                    fontSize = 12.sp,
                )
            }
        }

        val hasTags = !projectName.isNullOrBlank() || link.contentSaved || link.noise
        if (hasTags) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.horizontalScroll(rememberScrollState()),
            ) {
                if (!projectName.isNullOrBlank() && link.project != null) {
                    val tint = palette.projectTint(link.project)
                    LinkTagPill(text = projectName, fg = tint.ink, bg = tint.ground)
                }
                if (link.contentSaved) {
                    LinkTagPill(text = "HTML+MD", fg = palette.link, bg = palette.selected)
                }
                if (link.noise) {
                    LinkTagPill(text = "Noise", fg = palette.fault, bg = palette.faultGround)
                }
            }
        }

        Text(
            text = title,
            color = palette.text,
            fontSize = 15.sp,
            fontWeight = FontWeight.SemiBold,
            lineHeight = 20.sp,
            modifier = if (parsed != null) Modifier.clickable { onOpenUrl(parsed.toString()) } else Modifier,
        )

        if (link.summary.isNotBlank()) {
            Text(
                text = link.summary,
                color = palette.text,
                fontSize = 13.sp,
                lineHeight = 18.sp,
            )
        }

        if (link.note.isNotBlank()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(palette.panel, RoundedCornerShape(6.dp))
                    .padding(horizontal = 10.dp, vertical = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Box(
                    modifier = Modifier
                        .width(2.dp)
                        .height(18.dp)
                        .background(palette.link),
                )
                Text(
                    text = link.note,
                    color = palette.text,
                    fontSize = 13.sp,
                    lineHeight = 18.sp,
                )
            }
        }

        if (excerpt.isNotBlank()) {
            Text(
                text = excerpt,
                color = palette.text2,
                fontSize = 13.sp,
                lineHeight = 19.sp,
                maxLines = 4,
                overflow = TextOverflow.Ellipsis,
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                modifier = Modifier
                    .weight(1f)
                    .then(if (parsed != null) Modifier.clickable { onOpenUrl(parsed.toString()) } else Modifier)
                    .padding(end = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Text(
                    text = shortUrl,
                    color = palette.link,
                    fontSize = 12.sp,
                    fontFamily = JetBrainsMonoFontFamily,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (parsed != null) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.OpenInNew,
                        contentDescription = "Open link",
                        tint = palette.link,
                        modifier = Modifier.size(13.dp),
                    )
                }
            }
            OutlinedButton(
                onClick = onArchive,
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                shape = RoundedCornerShape(8.dp),
                modifier = Modifier.heightIn(min = 36.dp),
            ) {
                Text("Archive", color = palette.text, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            }
        }
    }
}

@Composable
private fun LinkTagPill(text: String, fg: androidx.compose.ui.graphics.Color, bg: androidx.compose.ui.graphics.Color) {
    Text(
        text = text,
        color = fg,
        fontSize = 11.sp,
        fontWeight = FontWeight.Medium,
        modifier = Modifier
            .clip(RoundedCornerShape(999.dp))
            .background(bg)
            .padding(horizontal = 8.dp, vertical = 2.dp),
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ShareLinkSheet(
    draft: SharedLinkDraft,
    state: UiState,
    onSave: suspend (url: String, title: String?, note: String?, project: Long?) -> SaveLinkOutcome,
    onDismiss: () -> Unit,
    onSaved: (queuedOffline: Boolean) -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val scope = rememberCoroutineScope()
    val sheetState = rememberBottomSheetState(initialValue = SheetValue.Hidden)
    val urlState = rememberTextFieldState(initialText = draft.url)
    val noteState = rememberTextFieldState(initialText = draft.note)
    var selectedProjectId by remember(draft) { mutableStateOf<Long?>(null) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    val sortedProjects = remember(state.projects) {
        state.projects.values.sortedBy { it.name.lowercase() }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = palette.raised,
        contentColor = palette.text,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .imePadding()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "Save link to Inbox",
                    color = palette.text,
                    fontSize = 18.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                if (!state.isConnected) {
                    Text(
                        text = "Offline · will queue",
                        color = palette.ask,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }
            }

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("Link URL", color = palette.text2, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(10.dp))
                        .background(palette.display)
                        .border(1.dp, palette.line, RoundedCornerShape(10.dp))
                        .padding(horizontal = 12.dp, vertical = 12.dp),
                ) {
                    if (urlState.text.isEmpty()) {
                        Text("https://x.com/...", color = palette.text3, fontSize = 14.sp)
                    }
                    BasicTextField(
                        state = urlState,
                        lineLimits = TextFieldLineLimits.SingleLine,
                        textStyle = TextStyle(
                            color = palette.text,
                            fontSize = 14.sp,
                            fontFamily = JetBrainsMonoFontFamily,
                        ),
                        cursorBrush = SolidColor(palette.focus),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }

            if (sortedProjects.isNotEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text("Project", color = palette.text2, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        ProjectChip(
                            label = "Inbox (no project)",
                            selected = selectedProjectId == null,
                            onClick = { selectedProjectId = null },
                        )
                        for (project in sortedProjects) {
                            ProjectChip(
                                label = project.name,
                                selected = selectedProjectId == project.id,
                                onClick = { selectedProjectId = project.id },
                            )
                        }
                    }
                }
            }

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("Note (optional)", color = palette.text2, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 84.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .background(palette.display)
                        .border(1.dp, palette.line, RoundedCornerShape(10.dp))
                        .padding(horizontal = 12.dp, vertical = 10.dp),
                ) {
                    if (noteState.text.isEmpty()) {
                        Text("Optional note (project or idea)", color = palette.text3, fontSize = 14.sp)
                    }
                    BasicTextField(
                        state = noteState,
                        lineLimits = TextFieldLineLimits.MultiLine(minHeightInLines = 3, maxHeightInLines = 6),
                        textStyle = TextStyle(
                            color = palette.text,
                            fontSize = 14.sp,
                            fontFamily = InterFontFamily,
                        ),
                        cursorBrush = SolidColor(palette.focus),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }

            error?.let { err ->
                Text(
                    text = err,
                    color = palette.fault,
                    fontSize = 13.sp,
                )
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedButton(
                    onClick = onDismiss,
                    enabled = !saving,
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 48.dp),
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Text("Cancel", color = palette.text)
                }
                Button(
                    onClick = {
                        val url = urlState.text.toString().trim()
                        if (url.isEmpty()) {
                            error = "Enter a link URL."
                            return@Button
                        }
                        saving = true
                        error = null
                        scope.launch {
                            when (val res = onSave(url, draft.title.ifBlank { null }, noteState.text.toString(), selectedProjectId)) {
                                SaveLinkOutcome.Saved -> {
                                    saving = false
                                    onSaved(false)
                                }
                                SaveLinkOutcome.QueuedOffline -> {
                                    saving = false
                                    onSaved(true)
                                }
                                is SaveLinkOutcome.Error -> {
                                    saving = false
                                    error = res.message
                                }
                            }
                        }
                    },
                    enabled = !saving && urlState.text.toString().isNotBlank(),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = palette.primary,
                        contentColor = palette.onPrimary,
                    ),
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 48.dp),
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Text(if (saving) "Saving…" else "Save", fontWeight = FontWeight.SemiBold)
                }
            }

            Spacer(Modifier.height(8.dp))
        }
    }
}

@Composable
private fun ProjectChip(label: String, selected: Boolean, onClick: () -> Unit) {
    val palette = BattlecruiserTheme.palette
    val bg = if (selected) palette.selected else palette.panel
    val border = if (selected) palette.primary else palette.line
    val fg = if (selected) palette.text else palette.text2
    Text(
        text = label,
        color = fg,
        fontSize = 13.sp,
        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
        maxLines = 1,
        modifier = Modifier
            .clip(RoundedCornerShape(999.dp))
            .background(bg)
            .border(1.dp, border, RoundedCornerShape(999.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 7.dp),
    )
}

private fun parseWebUrl(raw: String): Uri? {
    val uri = runCatching { Uri.parse(raw.trim()) }.getOrNull() ?: return null
    val scheme = uri.scheme?.lowercase() ?: return null
    return if (scheme == "http" || scheme == "https") uri else null
}
