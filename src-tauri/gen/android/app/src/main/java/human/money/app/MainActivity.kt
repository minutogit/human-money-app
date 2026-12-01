package human.money.app

import android.os.Bundle
import android.view.View
import android.view.WindowManager
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  private var tauriWebView: WebView? = null

  private val backCallback = object : OnBackPressedCallback(true) {
    override fun handleOnBackPressed() {
      val webView = tauriWebView
      if (webView == null) {
        if (!moveTaskToBack(true)) {
          isEnabled = false
          onBackPressedDispatcher.onBackPressed()
          if (!isFinishing) {
            isEnabled = true
          }
        }
        return
      }

      webView.evaluateJavascript(
        "(function(){ return Boolean(window.__humocoHandleBack && window.__humocoHandleBack()); })()"
      ) { result ->
        if (isFinishing || isDestroyed) return@evaluateJavascript
        if (result != "true") {
          if (!moveTaskToBack(true)) {
            isEnabled = false
            onBackPressedDispatcher.onBackPressed()
            if (!isFinishing) {
              isEnabled = true
            }
          }
        }
      }
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)

    // Prevent Android Recents / screenshot leaks in release builds while allowing debug UI inspection
    if (!BuildConfig.DEBUG) {
      window.setFlags(
        WindowManager.LayoutParams.FLAG_SECURE,
        WindowManager.LayoutParams.FLAG_SECURE
      )
    }

    val contentView = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(contentView) { view, windowInsets ->
      val insets = windowInsets.getInsets(
        WindowInsetsCompat.Type.systemBars() or
          WindowInsetsCompat.Type.displayCutout() or
          WindowInsetsCompat.Type.ime()
      )
      view.setPadding(insets.left, insets.top, insets.right, insets.bottom)
      WindowInsetsCompat.CONSUMED
    }

    onBackPressedDispatcher.addCallback(this, backCallback)
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    tauriWebView = webView
  }
}
