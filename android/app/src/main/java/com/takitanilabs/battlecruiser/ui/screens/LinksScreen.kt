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
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.OpenInNew
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.UnfoldMore
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.SaveLinkOutcome
import com.takitanilabs.battlecruiser.UiState
import com.takitanilabs.battlecruiser.data.SharedLinkDraft
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.proto.SavedLink
import com.takitanilabs.battlecruiser.ui.components.AppSheet
import com.takitanilabs.battlecruiser.ui.components.BarButton
import com.takitanilabs.battlecruiser.ui.components.ProjectSwatch
import com.takitanilabs.battlecruiser.ui.components.SearchField
import com.takitanilabs.battlecruiser.ui.components.Touch
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.InterFontFamily
import com.takitanilabs.battlecruiser.ui.theme.JetBrainsMonoFontFamily
import kotlinx.coroutines.delay

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LinksScreen(
    state: UiState,
    showBackButton: Boolean,
    onBack: () -> Unit,
    onRefresh: () -> Unit,
    onAddLink: () -> Unit,
    onArchiveLink: (Long) -> Unit,
    onUnsaved: () -> Unit,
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

    val countText = remember(filtered.size, active.size, query, state.linksLoaded, state.linksLoading) {
        when {
            query.isNotBlank() -> "${Formatter.count(filtered.size)} of ${Formatter.count(active.size)}"
            active.isNotEmpty() -> Formatter.counted(active.size, "link")
            state.linksLoaded -> "Inbox empty"
            state.linksLoading -> "Loading…"
            else -> "Not loaded"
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
                BarButton(Icons.AutoMirrored.Rounded.ArrowBack, "Back to the threads", onBack, tint = palette.text)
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
                        val waiting = state.queuedLinks.size - state.refusedLinks.size
                        if (waiting > 0) append(" · $waiting queued")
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

        // Otherwise Home is beside this and says it.
        if (showBackButton) UnsavedLinksBanner(state.refusedLinks, onUnsaved)

        if (active.isNotEmpty() || query.isNotEmpty()) {
            SearchField(
                state = filterState,
                hint = "Filter links",
                ground = palette.well,
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            )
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
                        state.linksLoading -> "Loading inbox…"
                        state.isConnected -> "The links are not here yet."
                        else -> "The links come when the computer is back."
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
        // The title alone is too low for a finger.
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .then(if (parsed != null) Modifier.clickable(onClickLabel = "Open link") { onOpenUrl(parsed.toString()) } else Modifier)
                .heightIn(min = Touch),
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
            )
        }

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
                    .then(
                        if (parsed != null) {
                            Modifier.clickable(onClickLabel = "Open link") { onOpenUrl(parsed.toString()) }
                        } else {
                            Modifier
                        },
                    )
                    .heightIn(min = Touch)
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
                modifier = Modifier.heightIn(min = Touch),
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

/** Saves a link. The project is chosen in the same picker as on Home, which finds every project. */
@Composable
fun ShareLinkSheet(
    draft: SharedLinkDraft,
    index: NavIndex,
    connected: Boolean,
    request: Request,
    onSave: suspend (url: String, title: String?, note: String?, host: String?, project: Long?) -> SaveLinkOutcome,
    onDismiss: () -> Unit,
    onSaved: (queuedOffline: Boolean) -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val urlState = rememberTextFieldState(initialText = draft.url)
    val noteState = rememberTextFieldState(initialText = draft.note)
    // With its computer: on another one the same number is another project.
    var chosen by rememberSaveable { mutableStateOf<Pair<String?, Long?>>(null to null) }
    val project = chosen.second.takeIf { chosen.first == index.host }
    var choosing by rememberSaveable { mutableStateOf(false) }

    fun save() = request.start {
        val outcome = onSave(
            urlState.text.toString(),
            draft.title.ifBlank { null },
            noteState.text.toString(),
            index.host,
            project,
        )
        if (outcome !is SaveLinkOutcome.Error) onSaved(outcome == SaveLinkOutcome.QueuedOffline)
        (outcome as? SaveLinkOutcome.Error)?.message
    }

    AppSheet(
        title = "Save link to Inbox",
        onDismiss = onDismiss,
        trailing = {
            if (!connected) {
                Text(
                    text = "Offline, will queue",
                    color = palette.ask,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        },
    ) { sheet ->
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .imePadding()
                .navigationBarsPadding()
                .padding(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Labelled("Link URL") {
                SheetField(
                    label = "Link URL",
                    state = urlState,
                    hint = "https://x.com/...",
                    lines = TextFieldLineLimits.SingleLine,
                    font = JetBrainsMonoFontFamily,
                )
            }
            Labelled("Project") {
                val shape = RoundedCornerShape(12.dp)
                val name = project?.let(index::projectName) ?: NO_PROJECT
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(shape)
                        .background(palette.display)
                        .border(1.dp, palette.line, shape)
                        .clickable(role = Role.Button, onClickLabel = "Choose a project") { choosing = true }
                        .heightIn(min = Touch)
                        .padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    project?.let { ProjectSwatch(it, size = 10.dp) }
                    Text(
                        text = name,
                        color = palette.text,
                        fontSize = 15.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Icon(
                        imageVector = Icons.Rounded.UnfoldMore,
                        contentDescription = null,
                        tint = palette.text3,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }
            Labelled("Note (optional)") {
                SheetField(
                    label = "Note",
                    state = noteState,
                    hint = "What it is for",
                    lines = TextFieldLineLimits.MultiLine(minHeightInLines = 3, maxHeightInLines = 6),
                    font = InterFontFamily,
                )
            }
            request.error?.let { Text(it, color = palette.fault, fontSize = 14.sp, lineHeight = 20.sp) }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(
                    onClick = sheet::close,
                    enabled = !request.running,
                    modifier = Modifier.weight(1f).heightIn(min = Touch),
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Text("Cancel", color = palette.text)
                }
                Button(
                    onClick = { save() },
                    enabled = !request.running && urlState.text.isNotBlank(),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = palette.primary,
                        contentColor = palette.onPrimary,
                    ),
                    modifier = Modifier.weight(1f).heightIn(min = Touch),
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Text(if (request.running) "Saving…" else "Save", fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }
    if (choosing) {
        ProjectPicker(
            live = index,
            selected = project,
            none = NO_PROJECT,
            counts = false,
            onSelect = { chosen = index.host to it },
            onDismiss = { choosing = false },
        )
    }
}

private const val NO_PROJECT = "Inbox (no project)"

@Composable
private fun Labelled(label: String, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(label, color = BattlecruiserTheme.palette.text2, fontSize = 13.sp, fontWeight = FontWeight.Medium)
        content()
    }
}

@Composable
private fun SheetField(label: String, state: TextFieldState, hint: String, lines: TextFieldLineLimits, font: FontFamily) {
    val palette = BattlecruiserTheme.palette
    val shape = RoundedCornerShape(12.dp)
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(palette.display)
            .border(1.dp, palette.line, shape)
            .heightIn(min = Touch)
            .padding(horizontal = 12.dp, vertical = 12.dp),
    ) {
        if (state.text.isEmpty()) Text(hint, color = palette.text3, fontSize = 15.sp)
        BasicTextField(
            state = state,
            lineLimits = lines,
            textStyle = TextStyle(color = palette.text, fontSize = 15.sp, lineHeight = 21.sp, fontFamily = font),
            cursorBrush = SolidColor(palette.focus),
            modifier = Modifier.fillMaxWidth().semantics { contentDescription = label },
        )
    }
}

private fun parseWebUrl(raw: String): Uri? {
    val uri = runCatching { Uri.parse(raw.trim()) }.getOrNull() ?: return null
    val scheme = uri.scheme?.lowercase() ?: return null
    return if (scheme == "http" || scheme == "https") uri else null
}
