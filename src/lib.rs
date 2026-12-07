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

// NOTE ON THE GAME MAKER ABI
//
// GameMaker's native extension bridge uses the C ABI with a very specific
// convention on 64-bit targets:
//
//   * every "real" argument is passed as a C `double`
//   * every "string" argument is passed as `const char *`
//   * a function returning a "real" must return a C `double`
//   * a function returning a "string" must return a `char *`
//
// C `bool` (1 byte in `al`) and `u64` would NOT be interpreted correctly by
// the runner, so all numeric entry points below use `f64`. The functions keep
// their historical names so old callers keep working.

/// Convert a C `double` GameMaker passes us into a saturating `u64`.
fn count_from_f64(count: f64) -> u64 {
    if !count.is_finite() || count <= 0.0 {
        0
    } else {
        count as u64
    }
}

/// # Safety
///
/// `game_id` and `user` must be either null or valid pointers to
/// NUL-terminated C strings that remain valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn achievementd_init(game_id: *const c_char, user: *const c_char) -> f64 {
    let (Some(game_id), Some(user)) = (c_string(game_id), c_string(user)) else {
        return 0.0;
    };

    let mut state = lock_state();
    state.game_id = Some(game_id);
    state.default_user = Some(user);
    state.socket_path = Some(default_socket_path());

    1.0
}

/// # Safety
///
/// `achievement_id` must be either null or a valid pointer to a
/// NUL-terminated C string that remains valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn achievementd_unlock(achievement_id: *const c_char) -> f64 {
    let Some(achievement_id) = c_string(achievement_id) else {
        return 0.0;
    };

    let Some((game_id, user)) = credentials() else {
        return 0.0;
    };

    let params = serde_json::json!({
        "game": game_id,
        "username": user,
        "achievements": [achievement_id],
    });

    if send_request("unlock", params).is_ok() {
        1.0
    } else {
        0.0
    }
}

/// # Safety
///
/// `event` must be either null or a valid pointer to a NUL-terminated C
/// string that remains valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn achievementd_event(event: *const c_char, count: f64) -> f64 {
    let Some(event) = c_string(event) else {
        return 0.0;
    };

    let Some((game_id, user)) = credentials() else {
        return 0.0;
    };

    let params = serde_json::json!({
        "game": game_id,
        "username": user,
        "event": event,
        "count": count_from_f64(count),
    });

    if send_request("event", params).is_ok() {
        1.0
    } else {
        0.0
    }
}

/// Holds the most recent snapshot string so it stays valid until the next call.
/// GameMaker copies the returned string immediately, so a single slot is enough.
static SNAPSHOT: Mutex<Option<CString>> = Mutex::new(None);

#[no_mangle]
pub extern "C" fn achievementd_snapshot() -> *const c_char {
    let mut slot = SNAPSHOT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = None;

    let Some((game_id, user)) = credentials() else {
        return std::ptr::null();
    };

    let params = serde_json::json!({
        "game": game_id,
        "username": user,
    });

    match send_request("snapshot", params) {
        Ok(result) => {
            let json = serde_json::to_string(&result).unwrap_or_default();
            match CString::new(json) {
                Ok(value) => {
                    let ptr = value.as_ptr();
                    *slot = Some(value);
                    ptr
                }
                Err(_) => std::ptr::null(),
            }
        }
        Err(_) => std::ptr::null(),
    }
}

/// Kept for ABI compatibility with earlier SDK copies. Snapshot strings are now
/// owned by the library, so this is intentionally a no-op.
///
/// # Safety
///
/// `ptr` is ignored; any value (including null) is accepted.
#[no_mangle]
pub unsafe extern "C" fn achievementd_free_string(_ptr: *mut c_char) {}

#[no_mangle]
pub extern "C" fn achievementd_is_available() -> f64 {
    let socket_path = get_socket_path();
    if UnixStream::connect(&socket_path).is_ok() {
        1.0
    } else {
        0.0
    }
}
