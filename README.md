# libachievementd

Native Rust library for communicating with [station-achievementd](https://github.com/IFSCstation/station-achievementd) via Unix socket.

## Building

```bash
cargo build --release
# Output: target/release/libachievementd_native.so
#
# GameMaker expects the file to be named `libachievementd.so`, so copy it:
cp target/release/libachievementd_native.so path/to/extensions/IFSCstationSDK/libachievementd.so
```

## GameMaker ABI notes

GameMaker's native extension bridge uses the C ABI with these rules on 64-bit:

- real arguments are passed as `double`
- string arguments are passed as `const char *`
- functions returning a real must return `double`
- functions returning a string must return `char *`

Because of that, all numeric entry points return `double` (`1.0` success / `0.0` failure)
and `achievementd_event` takes its `count` as a `double`. Returning a C `bool` or
taking a `u64` would be misinterpreted by the runner.

The snapshot string is owned by the library (one reusable slot), so GameMaker-aware
callers do not need `achievementd_free_string`. It is kept as a no-op for ABI
compatibility with older copies.

## FFI Functions

| Function | Description |
|----------|-------------|
| `achievementd_init(game_id, user)` | Initialize with game ID and username (returns `double`) |
| `achievementd_unlock(achievement_id)` | Unlock an achievement (returns `double`) |
| `achievementd_event(event, count)` | Increment event counter; `count` is `double` (returns `double`) |
| `achievementd_snapshot()` | Get JSON snapshot (returns `char *`, owned by the library) |
| `achievementd_free_string(ptr)` | No-op kept for compatibility |
| `achievementd_is_available()` | Check if daemon is reachable (returns `double`) |

## Protocol

Communicates with `achievementd` via Unix socket at `$XDG_RUNTIME_DIR/achievementd/achievementd.sock` using JSON line protocol.