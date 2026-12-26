package dev.portopus.app

import android.text.InputType
import android.view.inputmethod.EditorInfo

/** How the keyboard of the screen behaves in the field that has the focus. */
object Keyboard {
  /** A terminal gets each key as it is typed: nothing is suggested, corrected or learned. */
  @Volatile var raw = false

  /** Called by `RustWebView`; see `dev/android.mjs`. */
  @JvmStatic
  fun adapt(attributes: EditorInfo) {
    if (!raw || attributes.inputType == InputType.TYPE_NULL) return
    attributes.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
    attributes.imeOptions = attributes.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING or EditorInfo.IME_FLAG_NO_EXTRACT_UI
  }
}
