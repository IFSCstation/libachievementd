use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString};
use std::io::{BufRead, BufReader, Write};
use std::os::raw::c_char;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

const SOCKET_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Serialize)]
struct RequestEnvelope {
    v: u32,
    method: String,
    params: serde_json::Value,
}

#[derive(Deserialize)]
struct Response {
    ok: bool,
    result: Option<serde_json::Value>,
    error: Option<ApiError>,
}

#[derive(Deserialize)]
struct ApiError {
    code: String,
    message: String,
}

#[derive(Default)]
struct State {
    socket_path: Option<PathBuf>,
    game_id: Option<String>,
    default_user: Option<String>,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(State::default()))
}

fn lock_state() -> MutexGuard<'static, State> {
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn default_socket_path() -> PathBuf {
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(runtime_dir).join("achievementd/achievementd.sock")
}

fn get_socket_path() -> PathBuf {
    lock_state()
        .socket_path
        .clone()
        .unwrap_or_else(default_socket_path)
}

fn credentials() -> Option<(String, String)> {
    let state = lock_state();
    match (&state.game_id, &state.default_user) {
        (Some(game_id), Some(user)) => Some((game_id.clone(), user.clone())),
        _ => None,
    }
}

/// # Safety
///
/// `ptr` must be either null or a valid pointer to a NUL-terminated C string.
unsafe fn c_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }

    CStr::from_ptr(ptr).to_str().ok().map(str::to_owned)
}

fn send_request(method: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
    let socket_path = get_socket_path();

    let mut stream = UnixStream::connect(&socket_path)
        .map_err(|e| format!("connect {}: {}", socket_path.display(), e))?;

    stream
        .set_read_timeout(Some(SOCKET_TIMEOUT))
        .map_err(|e| format!("set read timeout: {}", e))?;
    stream
        .set_write_timeout(Some(SOCKET_TIMEOUT))
        .map_err(|e| format!("set write timeout: {}", e))?;

    let request = RequestEnvelope {
        v: 1,
        method: method.to_string(),
        params,
    };

    let request_line =
        serde_json::to_string(&request).map_err(|e| format!("serialize request: {}", e))? + "\n";

    stream
        .write_all(request_line.as_bytes())
        .map_err(|e| format!("write request: {}", e))?;
    stream
        .flush()
        .map_err(|e| format!("flush request: {}", e))?;

    let mut reader = BufReader::new(stream);
    let mut response_line = String::new();
    reader
        .read_line(&mut response_line)
        .map_err(|e| format!("read response: {}", e))?;

    let response: Response =
        serde_json::from_str(response_line.trim()).map_err(|e| format!("parse response: {}", e))?;

    if response.ok {
        Ok(response.result.unwrap_or(serde_json::Value::Null))
    } else if let Some(err) = response.error {
        Err(format!("{}: {}", err.code, err.message))
    } else {
        Err("unknown error".to_string())
    }
}

/// # Safety
///
/// `game_id` and `user` must be either null or valid pointers to
/// NUL-terminated C strings that remain valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn achievementd_init(game_id: *const c_char, user: *const c_char) -> bool {
    let (Some(game_id), Some(user)) = (c_string(game_id), c_string(user)) else {
        return false;
    };

    let mut state = lock_state();
    state.game_id = Some(game_id);
    state.default_user = Some(user);
    state.socket_path = Some(default_socket_path());

    true
}

/// # Safety
///
/// `achievement_id` must be either null or a valid pointer to a
/// NUL-terminated C string that remains valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn achievementd_unlock(achievement_id: *const c_char) -> bool {
    let Some(achievement_id) = c_string(achievement_id) else {
        return false;
    };

    let Some((game_id, user)) = credentials() else {
        return false;
    };

    let params = serde_json::json!({
        "game": game_id,
        "username": user,
        "achievements": [achievement_id],
    });

    send_request("unlock", params).is_ok()
}

/// # Safety
///
/// `event` must be either null or a valid pointer to a NUL-terminated C
/// string that remains valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn achievementd_event(event: *const c_char, count: u64) -> bool {
    let Some(event) = c_string(event) else {
        return false;
    };

    let Some((game_id, user)) = credentials() else {
        return false;
    };

    let params = serde_json::json!({
        "game": game_id,
        "username": user,
        "event": event,
        "count": count,
    });

    send_request("event", params).is_ok()
}

#[no_mangle]
pub extern "C" fn achievementd_snapshot() -> *mut c_char {
    let Some((game_id, user)) = credentials() else {
        return std::ptr::null_mut();
    };

    let params = serde_json::json!({
        "game": game_id,
        "username": user,
    });

    match send_request("snapshot", params) {
        Ok(result) => {
            let json = serde_json::to_string(&result).unwrap_or_default();
            CString::new(json)
                .map(|s| s.into_raw())
                .unwrap_or(std::ptr::null_mut())
        }
        Err(_) => std::ptr::null_mut(),
    }
}

/// # Safety
///
/// `ptr` must be null or a pointer previously returned by
/// [`achievementd_snapshot`] that has not already been freed.
#[no_mangle]
pub unsafe extern "C" fn achievementd_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

#[no_mangle]
pub extern "C" fn achievementd_is_available() -> bool {
    let socket_path = get_socket_path();
    UnixStream::connect(&socket_path).is_ok()
}
