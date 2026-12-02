// src-tauri/src/e2e_pilot.rs
// Feature-gated (`--features e2e-pilot`) local loopback bridge for real E2E testing.
// Never compiled into standard dev or release builds.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rand::RngCore;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Listener, LogicalSize, Manager};
use tauri_plugin_fs::FsExt;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
#[cfg(not(unix))]
use tokio::net::TcpListener;
#[cfg(unix)]
use tokio::net::UnixListener;
use tokio::sync::oneshot;

const MAX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;
const PILOT_REPLY_EVENT: &str = "e2e-pilot-reply";

type PendingMap = Arc<Mutex<HashMap<String, oneshot::Sender<PilotReply>>>>;

#[derive(Debug, Clone, Deserialize, Serialize)]
struct PilotReply {
    id: String,
    ok: bool,
    #[serde(default)]
    value: Option<serde_json::Value>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EvalRequest {
    js: String,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct ResizeRequest {
    width: f64,
    height: f64,
}

fn generate_hex_token() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn write_addr_file_secure(path: &Path, endpoint: &str, token: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let content = format!("{endpoint} {token}\n");
    std::fs::write(&tmp, content.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn maybe_start(app: &AppHandle) {
    if let Ok(exchange_dir) = std::env::var("HUMOCO_E2E_EXCHANGE_DIR") {
        let trimmed = exchange_dir.trim();
        if !trimmed.is_empty() {
            let path = std::path::PathBuf::from(trimmed);
            if let Err(e) = std::fs::create_dir_all(&path) {
                log::warn!(
                    "[e2e-pilot] Failed to create exchange dir {}: {e}",
                    path.display()
                );
            } else if let Some(scope) = app.try_fs_scope() {
                if let Err(e) = scope.allow_directory(&path, true) {
                    log::warn!("[e2e-pilot] Failed to allow exchange dir in fs scope: {e}");
                } else {
                    log::info!(
                        "[e2e-pilot] Allowed exchange dir in fs scope: {}",
                        path.display()
                    );
                }
            }
        }
    }

    let Ok(addr_file) = std::env::var("HUMOCO_PILOT_ADDR_FILE") else {
        return;
    };
    let addr_file = addr_file.trim().to_string();
    if addr_file.is_empty() {
        return;
    }

    let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
    let pending_listener = Arc::clone(&pending);
    app.listen(PILOT_REPLY_EVENT, move |event| {
        if let Ok(reply) = serde_json::from_str::<PilotReply>(event.payload()) {
            if let Ok(mut map) = pending_listener.lock() {
                if let Some(tx) = map.remove(&reply.id) {
                    let _ = tx.send(reply);
                }
            }
        }
    });

    let token = generate_hex_token();
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        #[cfg(unix)]
        {
            let sock_path = Path::new(&addr_file).with_extension("sock");
            if let Some(parent) = sock_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::remove_file(&sock_path);
            let listener = match UnixListener::bind(&sock_path) {
                Ok(l) => l,
                Err(e) => {
                    log::error!(
                        "[e2e-pilot] Failed to bind unix socket {}: {e}",
                        sock_path.display()
                    );
                    return;
                }
            };
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
            }
            let endpoint = format!("unix:{}", sock_path.display());
            if let Err(e) = write_addr_file_secure(Path::new(&addr_file), &endpoint, &token) {
                log::error!("[e2e-pilot] Failed to write pilot addr file {addr_file}: {e}");
                return;
            }
            log::info!("[e2e-pilot] Listening on {endpoint} (addr file: {addr_file})");

            loop {
                match listener.accept().await {
                    Ok((stream, _peer)) => {
                        let app_clone = app_handle.clone();
                        let pending_clone = Arc::clone(&pending);
                        let token_clone = token.clone();
                        tauri::async_runtime::spawn(async move {
                            handle_connection(stream, app_clone, pending_clone, &token_clone).await;
                        });
                    }
                    Err(e) => {
                        log::warn!("[e2e-pilot] Accept error: {e}");
                    }
                }
            }
        }
        #[cfg(not(unix))]
        {
            let listener = match TcpListener::bind("127.0.0.1:0").await {
                Ok(l) => l,
                Err(e) => {
                    log::error!("[e2e-pilot] Failed to bind loopback listener: {e}");
                    return;
                }
            };
            let local_addr = match listener.local_addr() {
                Ok(a) => a,
                Err(e) => {
                    log::error!("[e2e-pilot] Failed to read local_addr: {e}");
                    return;
                }
            };
            let endpoint = local_addr.to_string();
            if let Err(e) = write_addr_file_secure(Path::new(&addr_file), &endpoint, &token) {
                log::error!("[e2e-pilot] Failed to write pilot addr file {addr_file}: {e}");
                return;
            }
            log::info!("[e2e-pilot] Listening on http://{local_addr} (addr file: {addr_file})");

            loop {
                match listener.accept().await {
                    Ok((stream, _peer)) => {
                        let app_clone = app_handle.clone();
                        let pending_clone = Arc::clone(&pending);
                        let token_clone = token.clone();
                        tauri::async_runtime::spawn(async move {
                            handle_connection(stream, app_clone, pending_clone, &token_clone).await;
                        });
                    }
                    Err(e) => {
                        log::warn!("[e2e-pilot] Accept error: {e}");
                    }
                }
            }
        }
    });
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn read_http_request<S: AsyncRead + Unpin>(
    stream: &mut S,
) -> Result<ParsedHttpRequest, String> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .map_err(|_| "Request read timeout".to_string())?
            .map_err(|e| format!("Read error: {e}"))?;
        if n == 0 {
            return Err("Unexpected EOF".to_string());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > MAX_HTTP_HEADER_BYTES {
            return Err("Headers too large".to_string());
        }
    };

    let header_str = std::str::from_utf8(&buf[..header_end])
        .map_err(|_| "Invalid UTF-8 in headers".to_string())?;
    let mut lines = header_str.split("\r\n");
    let request_line = lines.next().ok_or_else(|| "Empty request".to_string())?;
    let mut req_parts = request_line.split_whitespace();
    let method = req_parts
        .next()
        .ok_or_else(|| "Missing HTTP method".to_string())?
        .to_string();
    let path = req_parts
        .next()
        .ok_or_else(|| "Missing HTTP path".to_string())?
        .to_string();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_len > MAX_HTTP_BODY_BYTES {
        return Err("Body too large".to_string());
    }

    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_len {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .map_err(|_| "Body read timeout".to_string())?
            .map_err(|e| format!("Body read error: {e}"))?;
        if n == 0 {
            return Err("Truncated HTTP body".to_string());
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_len);

    Ok(ParsedHttpRequest {
        method,
        path,
        headers,
        body,
    })
}

async fn write_response<S: AsyncWrite + Unpin>(
    stream: &mut S,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) {
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.shutdown().await;
}

async fn write_json<S: AsyncWrite + Unpin>(
    stream: &mut S,
    status: u16,
    reason: &str,
    value: serde_json::Value,
) {
    let bytes = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
    write_response(
        stream,
        status,
        reason,
        "application/json; charset=utf-8",
        &bytes,
    )
    .await;
}

async fn handle_connection<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    app: AppHandle,
    pending: PendingMap,
    expected_token: &str,
) {
    let req = match read_http_request(&mut stream).await {
        Ok(r) => r,
        Err(e) => {
            write_json(
                &mut stream,
                400,
                "Bad Request",
                serde_json::json!({ "ok": false, "error": e }),
            )
            .await;
            return;
        }
    };

    let provided_token = req
        .headers
        .get("x-pilot-token")
        .map(String::as_str)
        .unwrap_or("");
    if !constant_time_eq(provided_token.as_bytes(), expected_token.as_bytes()) {
        write_json(
            &mut stream,
            401,
            "Unauthorized",
            serde_json::json!({ "ok": false, "error": "Invalid X-Pilot-Token" }),
        )
        .await;
        return;
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/health") => {
            let has_window = app.get_webview_window("main").is_some();
            write_json(
                &mut stream,
                200,
                "OK",
                serde_json::json!({ "ok": true, "windowReady": has_window }),
            )
            .await;
        }
        ("POST", "/eval") => {
            let parsed: EvalRequest = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    write_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        serde_json::json!({ "ok": false, "error": format!("Invalid JSON: {e}") }),
                    )
                    .await;
                    return;
                }
            };
            match eval_in_main_webview(&app, &pending, &parsed.js, parsed.timeout_ms).await {
                Ok(reply) => {
                    write_json(
                        &mut stream,
                        200,
                        "OK",
                        serde_json::json!({
                            "ok": reply.ok,
                            "value": reply.value,
                            "error": reply.error
                        }),
                    )
                    .await;
                }
                Err(e) => {
                    write_json(
                        &mut stream,
                        500,
                        "Internal Server Error",
                        serde_json::json!({ "ok": false, "error": e }),
                    )
                    .await;
                }
            }
        }
        ("POST", "/resize") => {
            let parsed: ResizeRequest = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    write_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        serde_json::json!({ "ok": false, "error": format!("Invalid JSON: {e}") }),
                    )
                    .await;
                    return;
                }
            };
            let Some(window) = app.get_webview_window("main") else {
                write_json(
                    &mut stream,
                    503,
                    "Service Unavailable",
                    serde_json::json!({ "ok": false, "error": "Main window not found" }),
                )
                .await;
                return;
            };
            if !parsed.width.is_finite() || !parsed.height.is_finite() {
                write_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    serde_json::json!({ "ok": false, "error": "Width and height must be finite" }),
                )
                .await;
                return;
            }
            let _ = window.set_min_size(Some(LogicalSize::new(
                parsed.width.clamp(200.0, 320.0),
                parsed.height.clamp(200.0, 480.0),
            )));
            match window.set_size(LogicalSize::new(parsed.width, parsed.height)) {
                Ok(()) => {
                    write_json(&mut stream, 200, "OK", serde_json::json!({ "ok": true })).await;
                }
                Err(e) => {
                    write_json(
                        &mut stream,
                        500,
                        "Internal Server Error",
                        serde_json::json!({ "ok": false, "error": format!("Resize failed: {e}") }),
                    )
                    .await;
                }
            }
        }
        ("GET", "/screenshot") => match capture_screenshot_png(&app).await {
            Ok(png_bytes) => {
                write_response(&mut stream, 200, "OK", "image/png", &png_bytes).await;
            }
            Err(e) => {
                write_json(
                    &mut stream,
                    500,
                    "Internal Server Error",
                    serde_json::json!({ "ok": false, "error": e }),
                )
                .await;
            }
        },
        _ => {
            write_json(
                &mut stream,
                404,
                "Not Found",
                serde_json::json!({ "ok": false, "error": "Unknown route" }),
            )
            .await;
        }
    }
}

async fn eval_in_main_webview(
    app: &AppHandle,
    pending: &PendingMap,
    js: &str,
    timeout_ms: Option<u64>,
) -> Result<PilotReply, String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "Main webview window not found".to_string())?;
    let id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel::<PilotReply>();
    {
        let mut map = pending
            .lock()
            .map_err(|_| "Pending map poisoned".to_string())?;
        map.insert(id.clone(), tx);
    }

    let id_json = serde_json::to_string(&id).map_err(|e| e.to_string())?;
    let event_json = serde_json::to_string(PILOT_REPLY_EVENT).map_err(|e| e.to_string())?;
    let wrapped = format!(
        "(async()=>{{const __id={id_json};const __send=async(p)=>{{await window.__TAURI_INTERNALS__.invoke('plugin:event|emit',{{event:{event_json},payload:p}});}};try{{const __val=await(async()=>{{{js}\n}})();await __send({{id:__id,ok:true,value:__val===undefined?null:__val}});}}catch(__e){{const __m=__e&&__e.stack?String(__e.stack):String(__e);try{{await __send({{id:__id,ok:false,error:__m}});}}catch(_){{}}}}}})();"
    );

    if let Err(e) = window.eval(&wrapped) {
        if let Ok(mut map) = pending.lock() {
            map.remove(&id);
        }
        return Err(format!("webview.eval failed: {e}"));
    }

    let wait = Duration::from_millis(timeout_ms.unwrap_or(15_000).clamp(500, 60_000));
    match tokio::time::timeout(wait, rx).await {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(_)) => Err("Pilot reply channel closed".to_string()),
        Err(_) => {
            if let Ok(mut map) = pending.lock() {
                map.remove(&id);
            }
            Err(format!("Pilot eval timed out after {}ms", wait.as_millis()))
        }
    }
}

#[cfg(target_os = "linux")]
async fn capture_screenshot_png(app: &AppHandle) -> Result<Vec<u8>, String> {
    use webkit2gtk::WebViewExt;

    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "Main webview window not found".to_string())?;
    let (tx, rx) = oneshot::channel::<Result<Vec<u8>, String>>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let tx_cleanup = Arc::clone(&tx);

    window
        .with_webview(move |webview| {
            let inner = webview.inner();
            let tx_cb = Arc::clone(&tx);
            inner.snapshot(
                webkit2gtk::SnapshotRegion::Visible,
                webkit2gtk::SnapshotOptions::NONE,
                webkit2gtk::gio::Cancellable::NONE,
                move |res| {
                    let encoded = match res {
                        Ok(surface) => cairo_surface_to_png(surface),
                        Err(e) => Err(format!("WebKitGTK snapshot failed: {e}")),
                    };
                    if let Ok(mut guard) = tx_cb.lock() {
                        if let Some(sender) = guard.take() {
                            let _ = sender.send(encoded);
                        }
                    }
                },
            );
        })
        .map_err(|e| format!("with_webview failed: {e}"))?;

    match tokio::time::timeout(Duration::from_secs(10), rx).await {
        Ok(Ok(res)) => res,
        Ok(Err(_)) => Err("Screenshot channel closed".to_string()),
        Err(_) => {
            if let Ok(mut guard) = tx_cleanup.lock() {
                let _ = guard.take();
            }
            Err("Screenshot timed out after 10s".to_string())
        }
    }
}

#[cfg(target_os = "linux")]
fn argb32_to_png(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err(format!("Invalid snapshot dimensions: {width}x{height}"));
    }
    if stride < width * 4 || data.len() < height * stride {
        return Err("Cairo surface buffer shorter than dimensions".to_string());
    }
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let row_start = y * stride;
        for x in 0..width {
            let p = row_start + x * 4;
            #[cfg(target_endian = "little")]
            let (b, g, r, a) = (data[p], data[p + 1], data[p + 2], data[p + 3]);
            #[cfg(target_endian = "big")]
            let (a, r, g, b) = (data[p], data[p + 1], data[p + 2], data[p + 3]);

            if a == 255 {
                rgba.extend_from_slice(&[r, g, b, 255]);
            } else if a == 0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let a16 = a as u16;
                let unpre = |c: u8| -> u8 { ((c as u16 * 255 + a16 / 2) / a16).min(255) as u8 };
                rgba.extend_from_slice(&[unpre(r), unpre(g), unpre(b), a]);
            }
        }
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG write_header failed: {e}"))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| format!("PNG write_image_data failed: {e}"))?;
    }
    Ok(out)
}

#[cfg(target_os = "linux")]
fn cairo_surface_to_png(surface: cairo::Surface) -> Result<Vec<u8>, String> {
    let mut img = cairo::ImageSurface::try_from(surface)
        .map_err(|_| "WebKitGTK snapshot did not return a Cairo ImageSurface".to_string())?;
    let width = img.width();
    let height = img.height();
    if width <= 0 || height <= 0 {
        return Err(format!("Invalid snapshot dimensions: {width}x{height}"));
    }
    let stride = img.stride() as usize;
    let data = img
        .data()
        .map_err(|e| format!("Failed to read Cairo surface data: {e}"))?;
    argb32_to_png(&data, width as usize, height as usize, stride)
}

#[cfg(not(target_os = "linux"))]
async fn capture_screenshot_png(_app: &AppHandle) -> Result<Vec<u8>, String> {
    Err(
        "Native WebView screenshot capture is currently implemented for Linux WebKitGTK only"
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_rejects_mismatched_lengths_and_bytes() {
        assert!(constant_time_eq(b"abcdef", b"abcdef"));
        assert!(!constant_time_eq(b"abcdef", b"abcdeg"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
    }

    #[test]
    fn write_addr_file_secure_writes_endpoint_token_with_0600_mode() {
        let dir = std::env::temp_dir().join(format!("e2e-pilot-test-{}", uuid::Uuid::new_v4()));
        let file = dir.join("pilot.addr");
        write_addr_file_secure(&file, "unix:/tmp/test.sock", "0123456789abcdef").unwrap();
        let content = std::fs::read_to_string(&file).unwrap();
        assert_eq!(content, "unix:/tmp/test.sock 0123456789abcdef\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn argb32_to_png_unpremultiplies_and_encodes_valid_png() {
        // 2x1 pixels with 8-byte stride (little-endian BGRA):
        // px0 = opaque red (B=0, G=0, R=255, A=255), px1 = ~50% premultiplied green (B=0, G=128, R=0, A=128)
        #[cfg(target_endian = "little")]
        let raw = [0u8, 0, 255, 255, 0, 128, 0, 128];
        #[cfg(target_endian = "big")]
        let raw = [255u8, 255, 0, 0, 128, 0, 128, 0];

        let encoded = argb32_to_png(&raw, 2, 1, 8).unwrap();
        assert_eq!(&encoded[..8], b"\x89PNG\r\n\x1a\n");

        let decoder = png::Decoder::new(std::io::Cursor::new(&encoded));
        let mut reader = decoder.read_info().unwrap();
        let mut out = vec![0u8; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut out).unwrap();
        assert_eq!((info.width, info.height), (2, 1));
        assert_eq!(&out[0..4], &[255, 0, 0, 255]);
        assert_eq!(&out[4..8], &[0, 255, 0, 128]);
    }
}
