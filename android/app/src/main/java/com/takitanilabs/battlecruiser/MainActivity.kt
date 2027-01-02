package com.takitanilabs.battlecruiser

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.takitanilabs.battlecruiser.data.SharedLinkParser
import com.takitanilabs.battlecruiser.service.NotificationHelper
import com.takitanilabs.battlecruiser.service.ThreadAddress
import com.takitanilabs.battlecruiser.ui.screens.BattlecruiserRoot
import com.takitanilabs.battlecruiser.ui.screens.Overlays
import com.takitanilabs.battlecruiser.ui.theme.BattlecruiserTheme
import com.takitanilabs.battlecruiser.ui.theme.paletteFor

class MainActivity : ComponentActivity() {
    private val controller: BattlecruiserController
        get() = (application as BattlecruiserApp).controller

    private val over by viewModels<Overlays>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // An activity that is made again, or opened from the recent apps, has had its intent already.
        val seen = savedInstanceState != null || intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        if (!seen) handleIntent(intent)

        setContent {
            val state by controller.uiState.collectAsStateWithLifecycle()
            val systemDark = isSystemInDarkTheme()
            val palette = remember(state.preferences.theme, systemDark) {
                paletteFor(state.preferences.theme, systemDark)
            }

            SideEffect {
                val style = if (palette.isDark) {
                    SystemBarStyle.dark(Color.Transparent.toArgb())
                } else {
                    SystemBarStyle.light(Color.Transparent.toArgb(), Color.Transparent.toArgb())
                }
                enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
            }

            val lifecycleOwner = LocalLifecycleOwner.current
            DisposableEffect(lifecycleOwner) {
                val observer = LifecycleEventObserver { _, event ->
                    when (event) {
                        Lifecycle.Event.ON_RESUME -> controller.setForeground(true)
                        Lifecycle.Event.ON_PAUSE -> controller.setForeground(false)
                        else -> {}
                    }
                }
                lifecycleOwner.lifecycle.addObserver(observer)
                onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
            }

            BattlecruiserTheme(
                scheme = state.preferences.theme,
                proseSp = state.preferences.proseSp,
            ) {
                BattlecruiserRoot(state, controller, over)
            }
        }
    }

    override fun onStart() {
        super.onStart()
        controller.cameToFront()
    }

    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations) controller.wentToBack()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIntent(intent)
    }

    private fun handleIntent(intent: Intent?) {
        if (intent == null) return
        if (intent.action == Intent.ACTION_SEND && intent.type?.startsWith("text/") == true) {
            val text = intent.getStringExtra(Intent.EXTRA_TEXT)
            val subject = intent.getStringExtra(Intent.EXTRA_SUBJECT)
            val draft = SharedLinkParser.parse(rawUrl = null, rawText = text, rawSubject = subject)
            if (draft.url.isNotBlank() || draft.note.isNotBlank()) {
                over.share(draft, fromOutside = true)
            }
            // Clear action so activity recreation does not re-open the share sheet.
            intent.action = null
            return
        }
        if (intent.action == NotificationHelper.ACTION_OPEN_THREAD) {
            ThreadAddress.parse(intent.dataString)?.let {
                over.giveWay()
                controller.openThread(it)
            }
            intent.action = null
            intent.data = null
            return
        }
        val uri = intent.dataString
        if (!uri.isNullOrBlank() && uri.startsWith("battlecruiser://", ignoreCase = true)) {
            over.pair(uri)
        }
    }
}
