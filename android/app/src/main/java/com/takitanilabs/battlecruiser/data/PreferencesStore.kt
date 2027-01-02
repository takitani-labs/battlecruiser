package com.takitanilabs.battlecruiser.data

import android.content.Context
import androidx.compose.runtime.Immutable
import com.takitanilabs.battlecruiser.ui.theme.ThemeScheme
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

@Immutable
data class AppPreferences(
    val theme: ThemeScheme = ThemeScheme.System,
    val proseSp: Int = 15,
    val bubbleMessages: Boolean = true,
    val conversationTabs: Boolean = true,
    val backgroundService: Boolean = false,
    val notifyAsks: Boolean = true,
    val notifyEnds: Boolean = true,
    val activeHostId: String? = null,
)

class PreferencesStore(context: Context) {
    private val prefs = context.getSharedPreferences("bc_prefs", Context.MODE_PRIVATE)
    private val _state = MutableStateFlow(read())
    val state: StateFlow<AppPreferences> = _state.asStateFlow()

    private fun read(): AppPreferences = AppPreferences(
        theme = ThemeScheme.fromId(prefs.getString("theme", ThemeScheme.System.id)),
        proseSp = prefs.getInt("prose_sp", 15).coerceIn(12, 20),
        bubbleMessages = prefs.getBoolean("bubble_messages", true),
        conversationTabs = prefs.getBoolean("show_conversation_tabs", true),
        backgroundService = prefs.getBoolean("background_service", false),
        notifyAsks = prefs.getBoolean("notify_asks", true),
        notifyEnds = prefs.getBoolean("notify_ends", true),
        activeHostId = prefs.getString("active_host_id", null),
    )

    fun update(transform: (AppPreferences) -> AppPreferences) {
        val next = transform(_state.value)
        _state.value = next
        prefs.edit()
            .putString("theme", next.theme.id)
            .putInt("prose_sp", next.proseSp.coerceIn(12, 20))
            .putBoolean("bubble_messages", next.bubbleMessages)
            .putBoolean("show_conversation_tabs", next.conversationTabs)
            .putBoolean("background_service", next.backgroundService)
            .putBoolean("notify_asks", next.notifyAsks)
            .putBoolean("notify_ends", next.notifyEnds)
            .putString("active_host_id", next.activeHostId)
            .apply()
    }
}
