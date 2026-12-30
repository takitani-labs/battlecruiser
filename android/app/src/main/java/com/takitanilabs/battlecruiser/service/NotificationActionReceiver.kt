package com.takitanilabs.battlecruiser.service

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.app.RemoteInput
import com.takitanilabs.battlecruiser.BattlecruiserApp

class NotificationActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != NotificationHelper.ACTION_INLINE_REPLY) return
        val threadId = intent.getLongExtra(NotificationHelper.EXTRA_THREAD_ID, 0L)
        val accountId = intent.getLongExtra(NotificationHelper.EXTRA_ACCOUNT_ID, 0L)
        if (threadId <= 0L || accountId <= 0L) return
        val results = RemoteInput.getResultsFromIntent(intent) ?: return
        val replyText = results.getCharSequence(NotificationHelper.KEY_INLINE_REPLY)?.toString()?.trim()
            ?.takeIf { it.isNotEmpty() } ?: return

        val app = context.applicationContext as? BattlecruiserApp ?: return
        app.controller.sendInlineReply(threadId = threadId, accountId = accountId, text = replyText)
        NotificationHelper.cancelThread(context, threadId)
    }
}
