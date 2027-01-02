package com.takitanilabs.battlecruiser.ui.screens

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.model.Formatter
import com.takitanilabs.battlecruiser.nav.Found
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.nav.Navigator
import com.takitanilabs.battlecruiser.nav.RowList
import com.takitanilabs.battlecruiser.nav.Standing
import com.takitanilabs.battlecruiser.ui.components.AppSheet
import com.takitanilabs.battlecruiser.ui.components.RowActions
import com.takitanilabs.battlecruiser.ui.components.SearchField
import com.takitanilabs.battlecruiser.ui.components.TabularNumbers
import com.takitanilabs.battlecruiser.ui.components.ThreadList
import com.takitanilabs.battlecruiser.ui.components.current
import com.takitanilabs.battlecruiser.ui.components.holding
import com.takitanilabs.battlecruiser.ui.components.inSight
import com.takitanilabs.battlecruiser.ui.components.rememberMinute
import com.takitanilabs.battlecruiser.ui.components.rememberStill
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme

/** Every thread of the computer over the conversation, whatever Home shows. */
@Composable
fun Switcher(
    live: NavIndex,
    current: Long?,
    navigator: Navigator,
    onOpen: (Long) -> Unit,
    onMenu: (Long) -> Unit,
    onDismiss: () -> Unit,
    notice: @Composable () -> Unit,
) {
    val palette = BattlecruiserTheme.palette
    val still = rememberStill(live)
    val index = still.current()
    val now = rememberMinute()
    val field = rememberTextFieldState()
    val query = field.text.toString()
    var snoozedOpen by rememberSaveable { mutableStateOf(false) }
    var closedOpen by rememberSaveable { mutableStateOf(false) }
    var found by remember { mutableStateOf<Found?>(null) }
    LaunchedEffect(index, query) {
        found = if (query.isBlank()) null else navigator.find(index, null, query)
    }
    val results = found.takeIf { query.isNotBlank() }
    val rows = remember(index, results, snoozedOpen, closedOpen) {
        if (results != null) RowList.of(results.rows) else RowList.of(index.all, snoozedOpen, closedOpen)
    }
    AppSheet(
        title = "Threads",
        onDismiss = onDismiss,
        trailing = {
            Text(
                text = if (results == null) "${Formatter.count(live.counts.open)} open" else Formatter.counted(results.count, "match").replace("matchs", "matches"),
                color = palette.text3,
                fontSize = 14.sp,
                style = TabularNumbers,
                maxLines = 1,
            )
        },
    ) { sheet ->
        SearchField(
            state = field,
            hint = "Search all threads",
            onFocus = { if (it) sheet.grow() },
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
        )
        Box(Modifier.fillMaxSize()) {
            val whole = remember { LazyListState() }
            key(results?.query) {
                val list = if (results == null) whole else remember { LazyListState() }
                ThreadList(
                    rows = rows,
                    index = index,
                    live = live,
                    still = still,
                    project = null,
                    current = current,
                    now = now,
                    state = list,
                    actions = RowActions(
                        onOpen = { id ->
                            if (live.threads[id] != null) {
                                if (id != current) onOpen(id)
                                sheet.close()
                            }
                        },
                        onMenu = onMenu,
                        onDisclose = { if (it == Standing.Snoozed) snoozedOpen = !snoozedOpen else closedOpen = !closedOpen },
                    ),
                    modifier = Modifier.fillMaxSize().holding(still),
                ) {
                    Text(
                        text = if (results == null) "No open threads." else "Nothing matches \"${results.query.trim()}\".",
                        color = palette.text2,
                        fontSize = 14.sp,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 40.dp),
                    )
                }
            }
            Box(Modifier.align(Alignment.BottomCenter).inSight()) { notice() }
        }
    }
}
