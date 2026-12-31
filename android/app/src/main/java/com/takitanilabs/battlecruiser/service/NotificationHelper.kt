package com.takitanilabs.battlecruiser.service

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.RemoteInput
import androidx.core.content.ContextCompat
import com.takitanilabs.battlecruiser.MainActivity
import com.takitanilabs.battlecruiser.R
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState

object NotificationHelper {
    const val CHANNEL_NEEDS_YOU = "bc_needs_you"
    const val CHANNEL_DONE = "bc_done"
    const val CHANNEL_CONNECTION = "bc_connection"

    const val FOREGROUND_ID = 1
    const val EXTRA_THREAD_ID = "thread_id"
    const val EXTRA_ACCOUNT_ID = "account_id"
    const val KEY_INLINE_REPLY = "inline_reply_text"
    const val ACTION_INLINE_REPLY = "com.takitanilabs.battlecruiser.ACTION_INLINE_REPLY"

    fun ensureChannels(context: Context) {
        val mgr = context.getSystemService(NotificationManager::class.java) ?: return
        val asks = NotificationChannel(
            CHANNEL_NEEDS_YOU,
            "Agent needs you",
            NotificationManager.IMPORTANCE_HIGH,
        ).apply {
            description = "Approvals and questions waiting for your answer"
            enableVibration(true)
        }
        val done = NotificationChannel(
            CHANNEL_DONE,
            "Agent finished",
            NotificationManager.IMPORTANCE_DEFAULT,
        ).apply {
            description = "Completed, failed, or rate-limited turns"
        }
        val conn = NotificationChannel(
            CHANNEL_CONNECTION,
            "Background connection",
            NotificationManager.IMPORTANCE_MIN,
        ).apply {
            description = "Keeps a direct Tailscale link open for instant notifications"
            setShowBadge(false)
        }
        mgr.createNotificationChannels(listOf(asks, done, conn))
    }

    fun hasPermission(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED
    }

    fun buildConnectionNotification(context: Context, title: String, subtitle: String): Notification {
        ensureChannels(context)
        val openIntent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val pi = PendingIntent.getActivity(
            context,
            0,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(context, CHANNEL_CONNECTION)
            .setSmallIcon(R.drawable.ic_stat_battlecruiser)
            .setContentTitle(title)
            .setContentText(subtitle)
            .setOngoing(true)
            .setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setContentIntent(pi)
            .build()
    }

    fun notifyThread(
        context: Context,
        thread: ThreadInfo,
        projectName: String,
        body: String,
        needsYou: Boolean,
        quiet: Boolean,
    ) {
        if (!hasPermission(context)) return
        ensureChannels(context)

        val threadId = thread.id
        val notifId = threadNotificationId(threadId)

        val openIntent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra(EXTRA_THREAD_ID, threadId)
        }
        val contentPi = PendingIntent.getActivity(
            context,
            notifId,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val channel = if (needsYou) CHANNEL_NEEDS_YOU else CHANNEL_DONE
        val builder = NotificationCompat.Builder(context, channel)
            .setSmallIcon(R.drawable.ic_stat_battlecruiser)
            .setContentTitle(thread.title.ifBlank { "Battlecruiser" })
            .setContentText(body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setSubText(projectName.takeIf { it.isNotBlank() })
            .setAutoCancel(true)
            .setOnlyAlertOnce(quiet)
            .setSilent(quiet)
            .setWhen(if (thread.since > 0L) thread.since else System.currentTimeMillis())
            .setContentIntent(contentPi)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setPriority(if (needsYou) NotificationCompat.PRIORITY_HIGH else NotificationCompat.PRIORITY_DEFAULT)

        // Direct inline reply action for idle/finished threads.
        if (thread.state is ThreadState.Idle || thread.state is ThreadState.Background) {
            val remoteInput = RemoteInput.Builder(KEY_INLINE_REPLY)
                .setLabel("Reply to agent")
                .build()
            val replyIntent = Intent(context, NotificationActionReceiver::class.java).apply {
                action = ACTION_INLINE_REPLY
                putExtra(EXTRA_THREAD_ID, threadId)
                putExtra(EXTRA_ACCOUNT_ID, thread.config.account)
            }
            val replyFlags = PendingIntent.FLAG_UPDATE_CURRENT or
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
            val replyPi = PendingIntent.getBroadcast(context, notifId + 100_000, replyIntent, replyFlags)
            val replyAction = NotificationCompat.Action.Builder(
                R.drawable.ic_stat_battlecruiser,
                "Reply",
                replyPi,
            ).addRemoteInput(remoteInput).build()
            builder.addAction(replyAction)
        }

        try {
            NotificationManagerCompat.from(context).notify(notifId, builder.build())
        } catch (_: SecurityException) {
            // Permission revoked concurrently.
        }
    }

    fun cancelThread(context: Context, threadId: Long) {
        NotificationManagerCompat.from(context).cancel(threadNotificationId(threadId))
    }

    fun threadNotificationId(threadId: Long): Int =
        1000 + ((threadId.hashCode() and 0x0FFFFFFF) % 100_000)
}
