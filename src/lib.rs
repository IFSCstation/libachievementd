use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString};
use std::os::unix::net::UnixStream;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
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

static mut SOCKET_PATH: Option<PathBuf> = None;
static mut GAME_ID: Option<String> = None;
static mut DEFAULT_USER: Option<String> = None;

fn get_socket_path() -> PathBuf {
    unsafe {
        SOCKET_PATH.clone().unwrap_or_else(|| {
            let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
                .unwrap_or_else(|_| "/tmp".to_string());
            PathBuf::from(runtime_dir).join("achievementd/achievementd.sock")
        })
    }
}

fn send_request(method: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
    let socket_path = get_socket_path();
    
    let mut stream = UnixStream::connect(&socket_path)
        .map_err(|e| format!("connect {}: {}", socket_path.display(), e))?;
    
    stream.set_read_timeout(Some(SOCKET_TIMEOUT))
        .map_err(|e| format!("set read timeout: {}", e))?;
    stream.set_write_timeout(Some(SOCKET_TIMEOUT))
        .map_err(|e| format!("set write timeout: {}", e))?;

    let request = RequestEnvelope {
        v: 1,
        method: method.to_string(),
        params,
    };

    let request_line = serde_json::to_string(&request)
        .map_err(|e| format!("serialize request: {}", e))? + "\n";

    stream.write_all(request_line.as_bytes())
        .map_err(|e| format!("write request: {}", e))?;
    stream.flush()
        .map_err(|e| format!("flush request: {}", e))?;

    let mut reader = BufReader::new(stream);
    let mut response_line = String::new();
    reader.read_line(&mut response_line)
        .map_err(|e| format!("read response: {}", e))?;

    let response: Response = serde_json::from_str(&response_line.trim())
        .map_err(|e| format!("parse response: {}", e))?;

    if response.ok {
        Ok(response.result.unwrap_or(serde_json::Value::Null))
    } else if let Some(err) = response.error {
        Err(format!("{}: {}", err.code, err.message))
    } else {
        Err("unknown error".to_string())
    }
}

#[no_mangle]
pub extern "C" fn achievementd_init(
    game_id: *const std::os::raw::c_char,
    user: *const std::os::raw::c_char,
) -> bool {
    let game_id_str = unsafe {
        if game_id.is_null() { return false; }
        match CStr::from_ptr(game_id).to_str() { Ok(s) => s.to_string(), Err(_) => return false }
    };
    
    let user_str = unsafe {
        if user.is_null() { return false; }
        match CStr::from_ptr(user).to_str() { Ok(s) => s.to_string(), Err(_) => return false }
    };

    unsafe {
        GAME_ID = Some(game_id_str);
        DEFAULT_USER = Some(user_str);
        
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
            .unwrap_or_else(|_| "/tmp".to_string());
        SOCKET_PATH = Some(PathBuf::from(runtime_dir).join("achievementd/achievementd.sock"));
    }
    
    true
}

#[no_mangle]
pub extern "C" fn achievementd_unlock(
    achievement_id: *const std::os::raw::c_char,
) -> bool {
    let achievement_id_str = unsafe {
        if achievement_id.is_null() { return false; }
        match CStr::from_ptr(achievement_id).to_str() { Ok(s) => s.to_string(), Err(_) => return false }
    };

    let game_id = unsafe { GAME_ID.as_ref() }.cloned();
    let user = unsafe { DEFAULT_USER.as_ref() }.cloned();
    
    let (game_id, user) = match (game_id, user) {
        (Some(g), Some(u)) => (g, u),
        _ => return false,
    };

    let params = serde_json::json!({
        "game": game_id,
        "username": user,
        "achievements": [achievement_id_str],
    });

    send_request("unlock", params).is_ok()
}

#[no_mangle]
pub extern "C" fn achievementd_event(
    event: *const std::os::raw::c_char,
    count: u64,
) -> bool {
    let event_str = unsafe {
        if event.is_null() { return false; }
        match CStr::from_ptr(event).to_str() { Ok(s) => s.to_string(), Err(_) => return false }
    };

    let game_id = unsafe { GAME_ID.as_ref() }.cloned();
    let user = unsafe { DEFAULT_USER.as_ref() }.cloned();
    
    let (game_id, user) = match (game_id, user) {
        (Some(g), Some(u)) => (g, u),
        _ => return false,
    };

    let params = serde_json::json!({
        "game": game_id,
        "username": user,
        "event": event_str,
        "count": count,
    });

    send_request("event", params).is_ok()
}

#[no_mangle]
pub extern "C" fn achievementd_snapshot() -> *mut std::os::raw::c_char {
    let game_id = unsafe { GAME_ID.as_ref() }.cloned();
    let user = unsafe { DEFAULT_USER.as_ref() }.cloned();
    
    let (game_id, user) = match (game_id, user) {
        (Some(g), Some(u)) => (g, u),
        _ => return std::ptr::null_mut(),
    };

    let params = serde_json::json!({
        "game": game_id,
        "username": user,
    });

    match send_request("snapshot", params) {
        Ok(result) => {
            let json = serde_json::to_string(&result).unwrap_or_default();
            CString::new(json).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
        }
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn achievementd_free_string(ptr: *mut std::os::raw::c_char) {
    if !ptr.is_null() {
        unsafe { drop(CString::from_raw(ptr)); }
    }
}

#[no_mangle]
pub extern "C" fn achievementd_is_available() -> bool {
    let socket_path = get_socket_path();
    UnixStream::connect(&socket_path).is_ok()
}