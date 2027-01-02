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
import androidx.core.net.toUri
import com.takitanilabs.battlecruiser.MainActivity
import com.takitanilabs.battlecruiser.R
import com.takitanilabs.battlecruiser.proto.ThreadInfo
import com.takitanilabs.battlecruiser.proto.ThreadState

object NotificationHelper {
    const val CHANNEL_NEEDS_YOU = "bc_needs_you"
    const val CHANNEL_DONE = "bc_done"
    const val CHANNEL_CONNECTION = "bc_connection"

    private val places = ThreadPlaces()

    const val FOREGROUND_ID = 1
    private const val THREAD_ID = 1000
    private const val REPLY_WAITS_ID = 1001

    /** From here on, one for each text, so that the next reply that fails does not take the words of this one away. */
    private const val REPLY_FAILED_ID = 1_000_000
    const val ACTION_OPEN_THREAD = "com.takitanilabs.battlecruiser.ACTION_OPEN_THREAD"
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
        at: ThreadAddress,
        thread: ThreadInfo,
        projectName: String,
        alert: ThreadAlert,
    ) {
        val builder = about(context, at, if (alert.needsYou) CHANNEL_NEEDS_YOU else CHANNEL_DONE)
            .setContentTitle(thread.title.ifBlank { "Battlecruiser" })
            .setContentText(alert.body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(alert.body))
            .setSubText(projectName.takeIf { it.isNotBlank() })
            .setOnlyAlertOnce(alert.quiet)
            .setSilent(alert.quiet)
            .setWhen(if (thread.since > 0L) thread.since else System.currentTimeMillis())
            .setPriority(
                if (alert.needsYou) NotificationCompat.PRIORITY_HIGH else NotificationCompat.PRIORITY_DEFAULT,
            )

        // Direct inline reply action for idle/finished threads.
        if (thread.state is ThreadState.Idle || thread.state is ThreadState.Background) {
            val remoteInput = RemoteInput.Builder(KEY_INLINE_REPLY)
                .setLabel("Reply to agent")
                .build()
            val replyIntent = Intent(context, NotificationActionReceiver::class.java).apply {
                action = ACTION_INLINE_REPLY
                data = at.uri.toUri()
                putExtra(EXTRA_ACCOUNT_ID, thread.config.account)
            }
            val replyFlags = PendingIntent.FLAG_UPDATE_CURRENT or
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
            val replyPi = PendingIntent.getBroadcast(context, 0, replyIntent, replyFlags)
            val replyAction = NotificationCompat.Action.Builder(
                R.drawable.ic_stat_battlecruiser,
                "Reply",
                replyPi,
            ).addRemoteInput(remoteInput).build()
            builder.addAction(replyAction)
        }
        post(context, at, THREAD_ID, builder)
    }

    /** The reply is in here in full, because nothing else has it after this. False when Android would not show it. */
    fun notifyReplyFailed(context: Context, at: ThreadAddress, title: String, why: String, reply: String): Boolean {
        val text = "$why\n\nYour reply: $reply"
        val builder = about(context, at, CHANNEL_NEEDS_YOU)
            .setContentTitle("Reply not sent: ${title.ifBlank { "Battlecruiser" }}")
            .setContentText(why)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setPriority(NotificationCompat.PRIORITY_HIGH)
        return post(context, at, REPLY_FAILED_ID + (reply.hashCode() and 0xFFFFFF), builder)
    }

    /** In a place of its own, where it can be taken back without a look at what the thread asks by then. */
    fun notifyReplyWaits(context: Context, at: ThreadAddress, computer: String, reply: String) {
        val text = "It goes out when the app connects to $computer.\n\n$reply"
        val builder = about(context, at, CHANNEL_DONE)
            .setContentTitle("Your reply waits for $computer")
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setSilent(true)
        post(context, at, REPLY_WAITS_ID, builder)
    }

    fun cancelReplyWaits(context: Context, at: ThreadAddress) {
        NotificationManagerCompat.from(context).cancel(at.tag, REPLY_WAITS_ID)
    }

    private fun about(context: Context, at: ThreadAddress, channel: String): NotificationCompat.Builder {
        val open = Intent(context, MainActivity::class.java).apply {
            action = ACTION_OPEN_THREAD
            data = at.uri.toUri()
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        return NotificationCompat.Builder(context, channel)
            .setSmallIcon(R.drawable.ic_stat_battlecruiser)
            .setAutoCancel(true)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setContentIntent(
                PendingIntent.getActivity(
                    context,
                    0,
                    open,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
                ),
            )
    }

    private fun post(context: Context, at: ThreadAddress, id: Int, builder: NotificationCompat.Builder): Boolean {
        val manager = NotificationManagerCompat.from(context)
        if (!hasPermission(context) || !manager.areNotificationsEnabled()) return false
        ensureChannels(context)
        val ready = builder.build()
        if (manager.getNotificationChannelCompat(ready.channelId)?.importance == NotificationManagerCompat.IMPORTANCE_NONE) {
            return false
        }
        if (id == THREAD_ID) places.filled(at.tag)
        return try {
            manager.notify(at.tag, id, ready)
            true
        } catch (_: SecurityException) {
            // The permission went in between.
            false
        }
    }

    fun cancelThread(context: Context, at: ThreadAddress) {
        NotificationManagerCompat.from(context).cancel(at.tag, THREAD_ID)
    }

    suspend fun cancelReplied(context: Context, at: ThreadAddress) = places.clear(
        tag = at.tag,
        postAgain = { postAgain(context, at) },
        cancel = { cancelThread(context, at) },
    )

    private fun postAgain(context: Context, at: ThreadAddress): Boolean {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return false
        val shown = runCatching { manager.activeNotifications }.getOrNull().orEmpty()
            .firstOrNull { it.id == THREAD_ID && it.tag == at.tag } ?: return false
        val quiet = Notification.Builder.recoverBuilder(context, shown.notification).build()
        // Without the one that says that it was replied to, which has no public name.
        quiet.flags = Notification.FLAG_AUTO_CANCEL or Notification.FLAG_ONLY_ALERT_ONCE
        return runCatching { manager.notify(at.tag, THREAD_ID, quiet) }.isSuccess
    }

    /** Takes back what is still there about threads of this computer that are not open any more. */
    fun cancelInactive(context: Context, hostId: String, isOpen: (Long) -> Boolean) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        for (shown in runCatching { manager.activeNotifications }.getOrNull().orEmpty()) {
            val at = ThreadAddress.ofTag(shown.tag) ?: continue
            if (shown.id == THREAD_ID && at.hostId == hostId && !isOpen(at.threadId)) cancelThread(context, at)
        }
    }

    fun cancelHost(context: Context, hostId: String) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        for (shown in runCatching { manager.activeNotifications }.getOrNull().orEmpty()) {
            if (ThreadAddress.ofTag(shown.tag)?.hostId == hostId) manager.cancel(shown.tag, shown.id)
        }
    }
}
