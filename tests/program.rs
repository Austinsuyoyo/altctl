//! What altctl knows about the programs that are open.

use altctl::program::open;
use jiff::Timestamp;
use std::process::Command;

#[test]
fn a_program_never_seems_to_start_later_than_it_did() {
    let dir = std::env::temp_dir().join(format!("altctl-program-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let name = format!("nap{}", std::process::id());
    assert!(Command::new("install").arg("-m755").arg("/bin/sleep").arg(dir.join(&name)).status().unwrap().success());
    for _ in 0..30 {
        let mut child = Command::new(dir.join(&name)).arg("60").spawn().unwrap();
        let after = Timestamp::now();
        let started = open(&name, |_| true);
        child.kill().and_then(|()| child.wait()).unwrap();
        // Else a switch right after the start would take it for one that has the new login.
        assert!(started.len() == 1 && started[0] < after, "{started:?} is not before {after}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
