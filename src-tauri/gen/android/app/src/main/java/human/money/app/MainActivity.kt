package human.money.app

import android.Manifest
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Message
import android.view.View
import android.view.WindowManager
import android.webkit.ConsoleMessage
import android.webkit.GeolocationPermissions
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  companion object {
    private const val REQ_CAMERA = 1001
    private const val REQ_LOCATION = 1002
  }

  private var tauriWebView: WebView? = null
  private var pendingCameraRequest: PermissionRequest? = null
  private var pendingGeoOrigin: String? = null
  private var pendingGeoCallback: GeolocationPermissions.Callback? = null

  private val backCallback = object : OnBackPressedCallback(true) {
    override fun handleOnBackPressed() {
      val webView = tauriWebView
      if (webView == null) {
        isEnabled = false
        onBackPressedDispatcher.onBackPressed()
        if (!isFinishing) {
          isEnabled = true
        }
        return
      }

      webView.evaluateJavascript(
        "(function(){ return Boolean(window.__humocoHandleBack && window.__humocoHandleBack()); })()"
      ) { result ->
        if (result != "true") {
          isEnabled = false
          onBackPressedDispatcher.onBackPressed()
          if (!isFinishing) {
            isEnabled = true
          }
        }
      }
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)

    // Prevent Android Recents / screenshot leaks while viewing seeds, PINs, or vouchers
    window.setFlags(
      WindowManager.LayoutParams.FLAG_SECURE,
      WindowManager.LayoutParams.FLAG_SECURE
    )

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
    webView.settings.setGeolocationEnabled(true)

    val baseClient: WebChromeClient? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      webView.webChromeClient
    } else {
      null
    }

    webView.webChromeClient = object : WebChromeClient() {
      override fun onPermissionRequest(request: PermissionRequest) {
        runOnUiThread {
          val wantsCamera = request.resources.contains(PermissionRequest.RESOURCE_VIDEO_CAPTURE)
          if (wantsCamera) {
            val granted = ContextCompat.checkSelfPermission(
              this@MainActivity,
              Manifest.permission.CAMERA
            ) == PackageManager.PERMISSION_GRANTED
            if (granted) {
              request.grant(arrayOf(PermissionRequest.RESOURCE_VIDEO_CAPTURE))
            } else {
              pendingCameraRequest?.deny()
              pendingCameraRequest = request
              ActivityCompat.requestPermissions(
                this@MainActivity,
                arrayOf(Manifest.permission.CAMERA),
                REQ_CAMERA
              )
            }
          } else if (baseClient != null) {
            baseClient.onPermissionRequest(request)
          } else {
            request.deny()
          }
        }
      }

      override fun onPermissionRequestCanceled(request: PermissionRequest) {
        runOnUiThread {
          if (pendingCameraRequest == request) {
            pendingCameraRequest = null
          }
          baseClient?.onPermissionRequestCanceled(request)
        }
      }

      override fun onGeolocationPermissionsShowPrompt(
        origin: String,
        callback: GeolocationPermissions.Callback
      ) {
        runOnUiThread {
          val granted = ContextCompat.checkSelfPermission(
            this@MainActivity,
            Manifest.permission.ACCESS_COARSE_LOCATION
          ) == PackageManager.PERMISSION_GRANTED
          if (granted) {
            callback.invoke(origin, true, false)
          } else {
            pendingGeoCallback?.invoke(pendingGeoOrigin ?: origin, false, false)
            pendingGeoOrigin = origin
            pendingGeoCallback = callback
            ActivityCompat.requestPermissions(
              this@MainActivity,
              arrayOf(Manifest.permission.ACCESS_COARSE_LOCATION),
              REQ_LOCATION
            )
          }
        }
      }

      override fun onGeolocationPermissionsHidePrompt() {
        runOnUiThread {
          pendingGeoOrigin = null
          pendingGeoCallback = null
          baseClient?.onGeolocationPermissionsHidePrompt()
        }
      }

      override fun onShowFileChooser(
        view: WebView?,
        filePathCallback: ValueCallback<Array<Uri>>?,
        fileChooserParams: FileChooserParams?
      ): Boolean {
        return baseClient?.onShowFileChooser(view, filePathCallback, fileChooserParams)
          ?: super.onShowFileChooser(view, filePathCallback, fileChooserParams)
      }

      override fun onJsAlert(view: WebView?, url: String?, message: String?, result: JsResult?): Boolean {
        return baseClient?.onJsAlert(view, url, message, result)
          ?: super.onJsAlert(view, url, message, result)
      }

      override fun onJsConfirm(view: WebView?, url: String?, message: String?, result: JsResult?): Boolean {
        return baseClient?.onJsConfirm(view, url, message, result)
          ?: super.onJsConfirm(view, url, message, result)
      }

      override fun onJsPrompt(
        view: WebView?,
        url: String?,
        message: String?,
        defaultValue: String?,
        result: JsPromptResult?
      ): Boolean {
        return baseClient?.onJsPrompt(view, url, message, defaultValue, result)
          ?: super.onJsPrompt(view, url, message, defaultValue, result)
      }

      override fun onConsoleMessage(consoleMessage: ConsoleMessage?): Boolean {
        return baseClient?.onConsoleMessage(consoleMessage)
          ?: super.onConsoleMessage(consoleMessage)
      }

      override fun onProgressChanged(view: WebView?, newProgress: Int) {
        baseClient?.onProgressChanged(view, newProgress) ?: super.onProgressChanged(view, newProgress)
      }

      override fun onReceivedTitle(view: WebView?, title: String?) {
        baseClient?.onReceivedTitle(view, title) ?: super.onReceivedTitle(view, title)
      }

      override fun onShowCustomView(view: View?, callback: CustomViewCallback?) {
        baseClient?.onShowCustomView(view, callback) ?: super.onShowCustomView(view, callback)
      }

      override fun onHideCustomView() {
        baseClient?.onHideCustomView() ?: super.onHideCustomView()
      }

      override fun onCreateWindow(
        view: WebView?,
        isDialog: Boolean,
        isUserGesture: Boolean,
        resultMsg: Message?
      ): Boolean {
        return baseClient?.onCreateWindow(view, isDialog, isUserGesture, resultMsg)
          ?: super.onCreateWindow(view, isDialog, isUserGesture, resultMsg)
      }

      override fun onCloseWindow(window: WebView?) {
        baseClient?.onCloseWindow(window) ?: super.onCloseWindow(window)
      }

      override fun getDefaultVideoPoster(): Bitmap? {
        return baseClient?.defaultVideoPoster ?: super.getDefaultVideoPoster()
      }
    }
  }

  override fun onRequestPermissionsResult(
    requestCode: Int,
    permissions: Array<out String>,
    grantResults: IntArray
  ) {
    super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    val granted = grantResults.isNotEmpty() && grantResults[0] == PackageManager.PERMISSION_GRANTED
    when (requestCode) {
      REQ_CAMERA -> {
        val req = pendingCameraRequest
        pendingCameraRequest = null
        if (req != null) {
          if (granted) {
            req.grant(arrayOf(PermissionRequest.RESOURCE_VIDEO_CAPTURE))
          } else {
            req.deny()
          }
        }
      }
      REQ_LOCATION -> {
        val origin = pendingGeoOrigin
        val cb = pendingGeoCallback
        pendingGeoOrigin = null
        pendingGeoCallback = null
        if (origin != null && cb != null) {
          cb.invoke(origin, granted, false)
        }
      }
    }
  }
}
