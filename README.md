# libachievementd

Native Rust library for communicating with [station-achievementd](https://github.com/IFSCstation/station-achievementd) via Unix socket.

## Building

```bash
cargo build --release
# Output: target/release/libachievementd_native.so
```

## FFI Functions

| Function | Description |
|----------|-------------|
| `achievementd_init(game_id, user)` | Initialize with game ID and username |
| `achievementd_unlock(achievement_id)` | Unlock an achievement |
| `achievementd_event(event, count)` | Increment event counter |
| `achievementd_snapshot()` | Get JSON snapshot (returns allocated string) |
| `achievementd_free_string(ptr)` | Free string from snapshot |
| `achievementd_is_available()` | Check if daemon is reachable |

## Protocol

Communicates with `achievementd` via Unix socket at `$XDG_RUNTIME_DIR/achievementd/achievementd.sock` using JSON line protocol.