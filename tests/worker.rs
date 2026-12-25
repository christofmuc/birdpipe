use std::{
    fs::{self, File, TryLockError},
    process::Command,
    thread,
    time::{Duration, Instant},
};

// Exercise the real child process without requiring ONNX Runtime or model files.
// Both requests fail during manifest validation, before any model can load.
#[test]
fn concurrent_clients_receive_their_own_errors_then_worker_exits() {
    let exe = env!("CARGO_BIN_EXE_birdpipe");
    let root = std::env::temp_dir().join(format!("birdpipe-test-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let request = |name: &str, data: &str, expected: &str| {
        fs::write(root.join(name), data).unwrap();
        let reply = Command::new(exe)
            .current_dir(&root)
            .env("ORT_DYLIB_PATH", exe)
            .args([
                "--worker-dir",
                "private",
                "--idle-seconds",
                "1",
                "--manifest",
                name,
                "--report",
                "unused",
                "--detector",
                "mask",
            ])
            .output()
            .unwrap();
        assert!(!reply.status.success());
        let error = String::from_utf8_lossy(&reply.stderr);
        assert!(error.contains(expected), "{error}");
    };
    thread::scope(|scope| {
        scope.spawn(|| request("broken.json", "{", "Reading photo manifest"));
        scope.spawn(|| {
            request(
                "empty.json",
                r#"{"version":1,"photos":[]}"#,
                "at least one photo",
            )
        });
    });
    let dirs = fs::read_dir(root.join("private"))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(dirs.len(), 1);
    let dir = dirs[0].path();
    let lock = File::options()
        .read(true)
        .write(true)
        .open(dir.join("worker.lock"))
        .unwrap();
    assert!(matches!(lock.try_lock(), Err(TryLockError::WouldBlock)));
    let start = Instant::now();
    loop {
        if lock.try_lock().is_ok() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "worker failed to release lock"
        );
        thread::sleep(Duration::from_millis(50));
    }
    drop(lock);
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        assert!(matches!(
            path.extension().unwrap().to_str(),
            Some("lock" | "log")
        ));
    }
    fs::remove_dir_all(root).unwrap();
}
