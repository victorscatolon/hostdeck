package dev.portopus.app

import android.annotation.SuppressLint
import android.app.Activity
import android.os.Bundle
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import java.io.ByteArrayInputStream
import java.lang.ref.WeakReference
import java.util.UUID

/**
 * The HTML of a response. The page is hostile: this WebView has no bridge to the app, no network and
 * nowhere to go.
 */
class PreviewActivity : Activity() {
  class Page(val html: ByteArray, val contentType: String, val policy: String, val scripts: Boolean)

  private var view: WebView? = null

  @SuppressLint("SetJavaScriptEnabled")
  override fun onCreate(state: Bundle?) {
    super.onCreate(state)
    // Gone with the process: there is nothing left to show.
    val page = intent.getStringExtra(ID)?.let(pages::get) ?: return finish()
    open.add(WeakReference(this))
    val web = WebView(this)
    web.settings.apply {
      javaScriptEnabled = page.scripts
      allowFileAccess = false
      allowContentAccess = false
      domStorageEnabled = false
      setGeolocationEnabled(false)
      setSupportMultipleWindows(false)
      builtInZoomControls = true
      displayZoomControls = false
      useWideViewPort = true
      loadWithOverviewMode = true
    }
    web.webViewClient = Client(page)
    web.setDownloadListener { _, _, _, _, _ -> }
    val frame = FrameLayout(this)
    frame.addView(web, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
    ViewCompat.setOnApplyWindowInsetsListener(frame) { v, insets ->
      val bars: Insets = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime())
      v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
      WindowInsetsCompat.CONSUMED
    }
    setContentView(frame)
    view = web
    web.loadUrl(ADDRESS)
  }

  override fun onDestroy() {
    if (isFinishing) intent.getStringExtra(ID)?.let(pages::remove)
    view?.destroy()
    view = null
    super.onDestroy()
  }

  /** Answers its only address, and refuses every other one. */
  private class Client(private val page: Page) : WebViewClient() {
    override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
      if (request.url.toString() != ADDRESS || !request.isForMainFrame) {
        return WebResourceResponse("text/plain", "utf-8", 404, "Not Found", emptyMap(), ByteArrayInputStream(ByteArray(0)))
      }
      val type = page.contentType.substringBefore(';').trim()
      val charset = Regex("charset=\"?([^\";]+)", RegexOption.IGNORE_CASE).find(page.contentType)?.groupValues?.get(1)?.trim()
      val headers = mapOf(
        "Content-Security-Policy" to page.policy,
        "X-Content-Type-Options" to "nosniff",
        "Referrer-Policy" to "no-referrer",
        "Cache-Control" to "no-store",
      )
      return WebResourceResponse(type, charset, 200, "OK", headers, ByteArrayInputStream(page.html))
    }

    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true
  }

  companion object {
    const val ID = "id"
    private const val ADDRESS = "https://preview.invalid/"
    private const val MAX = 8
    private val pages = LinkedHashMap<String, Page>()
    private val open = mutableListOf<WeakReference<PreviewActivity>>()

    fun add(page: Page): String {
      while (pages.size >= MAX) pages.remove(pages.keys.first())
      return UUID.randomUUID().toString().also { pages[it] = page }
    }

    fun closeAll() {
      pages.clear()
      open.forEach { it.get()?.finish() }
      open.clear()
    }
  }
}
