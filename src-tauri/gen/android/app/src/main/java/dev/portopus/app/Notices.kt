package dev.portopus.app

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import java.util.concurrent.atomic.AtomicInteger

object Notices {
  const val KEEP = "open"
  const val NEWS = "news"
  const val TARGET = "dev.portopus.app.TARGET"
  /** The service uses 1. */
  private val next = AtomicInteger(100)

  fun channel(context: Context, id: String): String {
    val keep = id == KEEP
    val name = context.getString(if (keep) R.string.channel_open else R.string.channel_news)
    val importance = if (keep) NotificationManager.IMPORTANCE_LOW else NotificationManager.IMPORTANCE_DEFAULT
    context.getSystemService(NotificationManager::class.java).createNotificationChannel(NotificationChannel(id, name, importance))
    return id
  }

  fun allowed(context: Context) =
    Build.VERSION.SDK_INT < 33 || ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

  fun show(context: Context, title: String, body: String, target: String) {
    if (!allowed(context)) return
    val id = next.getAndIncrement()
    val open = Intent(context, MainActivity::class.java).putExtra(TARGET, target)
    val pending = PendingIntent.getActivity(context, id, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    val notification = NotificationCompat.Builder(context, channel(context, NEWS))
      .setSmallIcon(R.drawable.ic_notification)
      .setContentTitle(title.take(100))
      .setContentText(body.take(240))
      .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
      .setContentIntent(pending)
      .setAutoCancel(true)
      .build()
    try {
      NotificationManagerCompat.from(context).notify(id, notification)
    } catch (e: SecurityException) {
      // The permission was taken back in between.
    }
  }
}
