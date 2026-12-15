//! A panic leaves its log. In a process of its own: the hook it installs
//! is every thread's.

use std::fs;

#[test]
fn a_panic_leaves_a_log_said_once() {
    let dir = std::env::temp_dir().join(format!("med-crash-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    med::crash::install(dir.clone());

    let panicked = std::thread::Builder::new()
        .name("worker".into())
        .spawn(|| panic!("on purpose, {}", 42))
        .unwrap()
        .join();
    assert!(panicked.is_err());

    let logs: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
    assert_eq!(logs.len(), 1);
    let log = fs::read_to_string(logs[0].path()).unwrap();
    assert!(
        log.starts_with(&format!("med {} (", env!("CARGO_PKG_VERSION"))),
        "{log}"
    );
    assert!(log.contains("thread 'worker' panicked at "), "{log}");
    assert!(log.contains("tests/crash.rs:"), "{log}");
    assert!(log.contains("\non purpose, 42\n"), "{log}");

    // The next med says it, once.
    assert_eq!(med::crash::unsaid(&dir), Some(logs[0].path()));
    assert_eq!(med::crash::unsaid(&dir), None);
    fs::remove_dir_all(&dir).ok();
}
