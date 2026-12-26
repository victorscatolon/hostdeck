package dev.portopus.app

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.os.PersistableBundle
import android.provider.MediaStore
import android.util.Base64
import android.view.inputmethod.InputMethodManager
import androidx.activity.result.ActivityResult
import androidx.core.app.ActivityCompat
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.io.FileNotFoundException
import java.util.concurrent.Executors

@InvokeArg class ListenArgs { lateinit var channel: Channel }
@InvokeArg class PickArgs { var multiple = false; var directory = false; var keep = false }
@InvokeArg class PickSaveArgs { lateinit var name: String; var directory = false }
@InvokeArg class DeliverArgs { lateinit var path: String; lateinit var uri: String; var directory = false; var written = false }
@InvokeArg class BarsArgs { lateinit var color: String; var dark = false }
@InvokeArg class KeysArgs { var raw = false; var show = false }
@InvokeArg class KeepArgs { var sessions = 0; var transfers = 0 }
@InvokeArg class NoticeArgs { lateinit var title: String; lateinit var body: String; lateinit var target: String }
@InvokeArg class KeyArgs { lateinit var id: String; var key: String? = null }
@InvokeArg class TextArgs { lateinit var text: String }
@InvokeArg class ReadArgs { lateinit var image: String }
@InvokeArg class PreviewArgs { lateinit var html: String; lateinit var contentType: String; lateinit var policy: String; var scripts = false }

/** What the core asks of Android. The other side is `src-tauri/src/mobile.rs`. */
@TauriPlugin
class DevicePlugin(private val first: Activity) : Plugin(first) {
  /** The system may create the screen again, and this object stays. */
  private val activity: Activity get() = MainActivity.current ?: first
  private val worker = Executors.newCachedThreadPool()
  private val vaultKey get() = VaultKey(activity)
  private val clipboard get() = activity.getSystemService(ClipboardManager::class.java)
  private var channel: Channel? = null
  private var asked = false

  private fun fail(invoke: Invoke, e: Throwable) {
    val code = when (e) {
      is VaultKey.Failure -> e.code
      is FileNotFoundException -> "notFound"
      is SecurityException -> "denied"
      else -> "io"
    }
    invoke.reject(e.message ?: e.javaClass.simpleName, code)
  }

  /** Copying may take long: never on the thread of the interface. */
  private fun away(invoke: Invoke, work: () -> JSObject) {
    worker.execute {
      try {
        invoke.resolve(work())
      } catch (e: Exception) {
        fail(invoke, e)
      }
    }
  }

  @Command
  fun listen(invoke: Invoke) {
    channel = invoke.parseArgs(ListenArgs::class.java).channel
    invoke.resolve()
  }

  override fun onNewIntent(intent: Intent) {
    val target = intent.getStringExtra(Notices.TARGET) ?: return
    channel?.send(JSObject().put("type", "opened").put("target", target) as JSObject)
  }

  // Files

  @Command
  fun pick(invoke: Invoke) {
    val args = invoke.parseArgs(PickArgs::class.java)
    val intent = if (args.directory) Intent(Intent.ACTION_OPEN_DOCUMENT_TREE) else {
      // The kinds of file are not filtered: Android does not know most of the extensions.
      Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, args.multiple)
    }
    start(invoke, intent, "picked")
  }

  private fun start(invoke: Invoke, intent: Intent, callback: String) {
    try {
      startActivityForResult(invoke, intent, callback)
    } catch (e: Exception) {
      invoke.reject("no app to choose files", "unsupported")
    }
  }

  @ActivityCallback
  fun picked(invoke: Invoke, result: ActivityResult) {
    val args = invoke.parseArgs(PickArgs::class.java)
    val data = result.data
    val many = data?.clipData
    val uris = if (many != null) (0 until many.itemCount).map { many.getItemAt(it).uri } else listOfNotNull(data?.data)
    if (result.resultCode != Activity.RESULT_OK || uris.isEmpty()) return invoke.reject("cancelled", "cancelled")
    away(invoke) {
      val paths = JSArray()
      for (uri in uris) paths.put(if (args.directory) Files.bringTree(activity, uri) else Files.bring(activity, uri, args.keep))
      JSObject().apply { put("paths", paths) }
    }
  }

  @Command
  fun pickSave(invoke: Invoke) {
    val args = invoke.parseArgs(PickSaveArgs::class.java)
    val intent = if (args.directory) Intent(Intent.ACTION_OPEN_DOCUMENT_TREE) else {
      Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("application/octet-stream").putExtra(Intent.EXTRA_TITLE, args.name)
    }
    start(invoke, intent, "savePicked")
  }

  @ActivityCallback
  fun savePicked(invoke: Invoke, result: ActivityResult) {
    val args = invoke.parseArgs(PickSaveArgs::class.java)
    val uri = result.data?.data
    if (result.resultCode != Activity.RESULT_OK || uri == null) return invoke.reject("cancelled", "cancelled")
    away(invoke) {
      val file = Files.outgoing(activity, args.name)
      if (args.directory) file.mkdirs()
      JSObject().apply {
        put("path", file.path)
        put("uri", uri.toString())
      }
    }
  }

  @Command
  fun deliver(invoke: Invoke) {
    val args = invoke.parseArgs(DeliverArgs::class.java)
    val uri = Uri.parse(args.uri)
    val file = File(args.path)
    away(invoke) {
      try {
        if (args.written && args.directory) Files.sendTree(activity, file, uri)
        else if (args.written) Files.send(activity, file, uri)
        else if (!args.directory) Files.forget(activity, uri)
      } finally {
        file.parentFile?.deleteRecursively()
      }
      JSObject()
    }
  }

  // Screen

  @Command
  fun bars(invoke: Invoke) {
    val args = invoke.parseArgs(BarsArgs::class.java)
    activity.runOnUiThread {
      try {
        MainActivity.bars = Color.parseColor(args.color) to args.dark
        (activity as? MainActivity)?.paintBars()
        invoke.resolve()
      } catch (e: Exception) {
        fail(invoke, e)
      }
    }
  }

  @Command
  fun hide(invoke: Invoke) {
    activity.moveTaskToBack(true)
    invoke.resolve()
  }

  @Command
  fun keys(invoke: Invoke) {
    val args = invoke.parseArgs(KeysArgs::class.java)
    activity.runOnUiThread {
      Keyboard.raw = args.raw
      val input = activity.getSystemService(InputMethodManager::class.java)
      activity.currentFocus?.let {
        input.restartInput(it)
        if (args.show) input.showSoftInput(it, 0)
      }
      invoke.resolve()
    }
  }

  // What happens with the app away

  @Command
  fun keepAlive(invoke: Invoke) {
    val args = invoke.parseArgs(KeepArgs::class.java)
    try {
      if (args.sessions + args.transfers > 0) askToNotify()
      KeepAliveService.update(activity, args.sessions, args.transfers)
      invoke.resolve()
    } catch (e: Exception) {
      fail(invoke, e)
    }
  }

  /** Once per run, when there is a reason: the service works without it, but nobody sees it. */
  private fun askToNotify() {
    if (asked || Notices.allowed(activity)) return
    asked = true
    if (Build.VERSION.SDK_INT >= 33) ActivityCompat.requestPermissions(activity, arrayOf(Manifest.permission.POST_NOTIFICATIONS), 71)
  }

  @Command
  fun notify(invoke: Invoke) {
    val args = invoke.parseArgs(NoticeArgs::class.java)
    askToNotify()
    Notices.show(activity, args.title, args.body, args.target)
    invoke.resolve()
  }

  // Key of the vault

  @Command
  fun keyAvailable(invoke: Invoke) = invoke.resolve(JSObject().apply { put("available", vaultKey.available()) })

  private fun onScreen(invoke: Invoke, work: () -> Unit) = activity.runOnUiThread {
    try {
      work()
    } catch (e: Exception) {
      fail(invoke, e)
    }
  }

  @Command
  fun keySave(invoke: Invoke) {
    val args = invoke.parseArgs(KeyArgs::class.java)
    onScreen(invoke) {
      vaultKey.save(args.id, Base64.decode(args.key, Base64.NO_WRAP)) { done -> done.fold({ invoke.resolve() }, { fail(invoke, it) }) }
    }
  }

  @Command
  fun keyLoad(invoke: Invoke) {
    val args = invoke.parseArgs(KeyArgs::class.java)
    onScreen(invoke) {
      vaultKey.load(args.id) { done ->
        done.fold({ key ->
          invoke.resolve(JSObject().apply { put("key", Base64.encodeToString(key, Base64.NO_WRAP)) })
          key.fill(0)
        }, { fail(invoke, it) })
      }
    }
  }

  @Command
  fun keyDelete(invoke: Invoke) {
    try {
      vaultKey.delete(invoke.parseArgs(KeyArgs::class.java).id)
      invoke.resolve()
    } catch (e: Exception) {
      fail(invoke, e)
    }
  }

  // Clipboard

  private val secretLabel = "Portopus secret"

  @Command
  fun copySecret(invoke: Invoke) {
    val clip = ClipData.newPlainText(secretLabel, invoke.parseArgs(TextArgs::class.java).text)
    val sensitive = if (Build.VERSION.SDK_INT >= 33) ClipDescription.EXTRA_IS_SENSITIVE else "android.content.extra.IS_SENSITIVE"
    clip.description.extras = PersistableBundle().apply { putBoolean(sensitive, true) }
    clipboard.setPrimaryClip(clip)
    invoke.resolve()
  }

  /** With the app away the system does not tell what is there, and clearing is the safe side. */
  @Command
  fun clearSecret(invoke: Invoke) {
    val now = clipboard.primaryClipDescription
    if (now == null || now.label == secretLabel) clipboard.clearPrimaryClip28()
    invoke.resolve()
  }

  private fun ClipboardManager.clearPrimaryClip28() {
    if (Build.VERSION.SDK_INT >= 28) clearPrimaryClip() else setPrimaryClip(ClipData.newPlainText("", ""))
  }

  @Command
  fun readClipboard(invoke: Invoke) {
    val target = File(invoke.parseArgs(ReadArgs::class.java).image)
    val item = clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
    val text = item?.text?.toString().orEmpty()
    val uri = item?.uri
    if (text.isNotEmpty()) return invoke.resolve(JSObject().apply { put("type", "text"); put("text", text) })
    if (uri == null || activity.contentResolver.getType(uri)?.startsWith("image/") != true) {
      return invoke.resolve(JSObject().apply { put("type", "empty") })
    }
    away(invoke) {
      target.parentFile?.mkdirs()
      target.outputStream().use { image(uri).compress(Bitmap.CompressFormat.PNG, 100, it) }
      JSObject().apply {
        put("type", "files")
        put("paths", JSArray().apply { put(target.path) })
      }
    }
  }

  @Suppress("DEPRECATION")
  private fun image(uri: Uri): Bitmap =
    if (Build.VERSION.SDK_INT >= 28) ImageDecoder.decodeBitmap(ImageDecoder.createSource(activity.contentResolver, uri)) { decoder, _, _ ->
      decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    } else MediaStore.Images.Media.getBitmap(activity.contentResolver, uri)

  // Preview of a response

  @Command
  fun openPreview(invoke: Invoke) {
    val args = invoke.parseArgs(PreviewArgs::class.java)
    val page = PreviewActivity.Page(Base64.decode(args.html, Base64.NO_WRAP), args.contentType, args.policy, args.scripts)
    activity.runOnUiThread { activity.startActivity(Intent(activity, PreviewActivity::class.java).putExtra(PreviewActivity.ID, PreviewActivity.add(page))) }
    invoke.resolve()
  }

  @Command
  fun closePreviews(invoke: Invoke) {
    activity.runOnUiThread { PreviewActivity.closeAll() }
    invoke.resolve()
  }
}
