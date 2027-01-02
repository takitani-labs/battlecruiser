package com.takitanilabs.battlecruiser.service

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.content.ContextCompat
import com.takitanilabs.battlecruiser.BattlecruiserApp
import com.takitanilabs.battlecruiser.nav.OpenCounts
import com.takitanilabs.battlecruiser.net.LinkState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/**
 * Optional foreground service that keeps the direct Tailscale WebSocket alive in the background
 * for instant native Android notifications without Google/FCM relays.
 */
class BattlecruiserService : Service() {
    companion object {
        fun start(context: Context) {
            val intent = Intent(context, BattlecruiserService::class.java)
            ContextCompat.startForegroundService(context, intent)
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, BattlecruiserService::class.java))
        }
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    override fun onCreate() {
        super.onCreate()
        val app = application as BattlecruiserApp
        val initial = NotificationHelper.buildConnectionNotification(
            this,
            "Battlecruiser",
            "Connecting over Tailscale",
        )
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(
                NotificationHelper.FOREGROUND_ID,
                initial,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_REMOTE_MESSAGING,
            )
        } else {
            startForeground(NotificationHelper.FOREGROUND_ID, initial)
        }

        app.controller.ensureConnected()
        scope.launch {
            val link = app.controller.uiState.map { it.activeHost?.label to it.linkState }.distinctUntilChanged()
            val counts = app.controller.navigator.index.map { it.counts }.distinctUntilChanged()
            combine(link, counts) { (host, state), open -> (host ?: "Battlecruiser") to subtitle(state, open) }
                .distinctUntilChanged()
                .collect { (host, subtitle) ->
                    val notif = NotificationHelper.buildConnectionNotification(this@BattlecruiserService, host, subtitle)
                    val mgr = getSystemService(android.app.NotificationManager::class.java)
                    mgr?.notify(NotificationHelper.FOREGROUND_ID, notif)
                }
        }
    }

    private fun subtitle(state: LinkState, counts: OpenCounts): String = when (state) {
        is LinkState.Connected -> buildList {
            if (counts.waiting > 0) add("${counts.waiting} waiting for you")
            if (counts.working > 0) add("${counts.working} working")
            if (isEmpty()) add("Connected")
        }.joinToString(" · ")
        is LinkState.Connecting -> "Connecting…"
        is LinkState.Reconnecting -> "Reconnecting…"
        LinkState.AuthLost -> "Pairing expired. Open the app"
        is LinkState.ProtocolMismatch -> "Update needed. Open the app"
        LinkState.Disconnected -> "Disconnected"
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val app = application as BattlecruiserApp
        if (!app.preferences.state.value.backgroundService || app.controller.uiState.value.activeHost == null) {
            stopSelf()
            return START_NOT_STICKY
        }
        return START_STICKY
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
