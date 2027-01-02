package com.takitanilabs.battlecruiser.service

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.app.RemoteInput
import com.takitanilabs.battlecruiser.BattlecruiserApp

class NotificationActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != NotificationHelper.ACTION_INLINE_REPLY) return
        val at = ThreadAddress.parse(intent.dataString) ?: return
        val accountId = intent.getLongExtra(NotificationHelper.EXTRA_ACCOUNT_ID, 0L)
        if (accountId <= 0L) return
        val reply = RemoteInput.getResultsFromIntent(intent)
            ?.getCharSequence(NotificationHelper.KEY_INLINE_REPLY)?.toString() ?: return

        val app = context.applicationContext as? BattlecruiserApp ?: return
        // Android may stop the process as soon as this returns, so it waits for the answer for a moment.
        val pending = goAsync()
        app.controller.sendInlineReply(at, accountId, reply, done = pending::finish)
    }
}
