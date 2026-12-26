package dev.portopus.app

import android.os.Build
import android.os.Bundle
import android.view.View
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // The list of recent apps would show what is in the vault.
    if (Build.VERSION.SDK_INT >= 33) setRecentsScreenshotEnabled(false)
    // The page stays between the bars and above the keyboard, whatever the version of the WebView.
    val content = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val space = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime())
      view.setPadding(space.left, space.top, space.right, space.bottom)
      WindowInsetsCompat.CONSUMED
    }
    current = this
    paintBars()
  }

  override fun onDestroy() {
    if (current === this) current = null
    super.onDestroy()
  }

  /** In the colour of the theme of the page, which only tells it when it changes. */
  fun paintBars() {
    val (color, dark) = bars ?: return
    findViewById<View>(android.R.id.content).setBackgroundColor(color)
    WindowCompat.getInsetsController(window, window.decorView).apply {
      isAppearanceLightStatusBars = !dark
      isAppearanceLightNavigationBars = !dark
    }
  }

  companion object {
    @Volatile var current: MainActivity? = null
      private set

    /** Colour, and whether it is a dark one. */
    @Volatile var bars: Pair<Int, Boolean>? = null
  }
}
