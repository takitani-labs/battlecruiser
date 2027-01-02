package com.takitanilabs.battlecruiser.ui.components

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.takitanilabs.battlecruiser.nav.NavIndex
import com.takitanilabs.battlecruiser.nav.NavRow
import com.takitanilabs.battlecruiser.nav.RowList
import com.takitanilabs.battlecruiser.nav.Still

/** The rows of Home and of the switcher. See [NavRowView] for what `index` and `live` are. */
@Composable
fun ThreadList(
    rows: RowList,
    index: NavIndex,
    live: NavIndex,
    still: Still<NavIndex>,
    project: Long?,
    current: Long?,
    now: Long,
    state: LazyListState,
    actions: RowActions,
    modifier: Modifier = Modifier,
    empty: @Composable LazyItemScope.(alone: Boolean) -> Unit,
) {
    HoldWhileScrolling(still, state)
    KeepPlace(state, rows)
    LazyColumn(
        state = state,
        modifier = modifier,
        contentPadding = PaddingValues(bottom = 12.dp),
    ) {
        items(
            count = rows.size,
            key = { rows[it].key },
            contentType = { at ->
                when (val row = rows[at]) {
                    is NavRow.Thread -> if (row.nested) 1 else 0
                    is NavRow.Heading -> 2
                    is NavRow.Context -> 3
                    is NavRow.Disclosure -> 4
                    NavRow.Empty -> 5
                }
            },
        ) { at ->
            val row = rows[at]
            if (row is NavRow.Empty) {
                empty(rows.size == 1)
            } else {
                NavRowView(
                    row = row,
                    index = index,
                    live = live,
                    project = project,
                    current = current,
                    now = now,
                    divided = at + 1 < rows.size && rows[at + 1].let { it is NavRow.Thread || it is NavRow.Context },
                    actions = actions,
                )
            }
        }
    }
}
