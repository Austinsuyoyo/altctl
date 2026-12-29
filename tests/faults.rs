//! The computer fails: writes that the disk refuses, a process that dies anywhere, a server that takes its time.

mod common;

use common::{Fault, Home, login};
use std::fs;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const ALL: [&str; 3] = ["own", "ann", "bob"];

/// Runs altctl with files of at most `blocks` * 512 bytes, as on a disk that is full. `deadly`: the
/// signal for it kills the process in the middle of the write; otherwise the write is an error.
fn limited(home: &Home, blocks: u32, deadly: bool, args: &[&str]) -> std::process::Output {
    let trap = if deadly { "" } else { "trap '' XFSZ;" };
    let mut c = Command::new("sh");
    c.args(["-c", &format!("{trap} ulimit -c 0; ulimit -f {blocks}; exec \"$0\" \"$@\""), env!("CARGO_BIN_EXE_altctl")]).args(args);
    c.env_clear().env("HOME", &home.dir).env("PATH", "/usr/bin:/bin").env("ALTCTL_TEST_API", &home.server.url);
    c.output().unwrap()
}

/// Makes ~/.claude.json larger than 8 KiB, as real ones are. The login stays small.
fn large_config(home: &Home) {
    let file = home.dir.join(".claude.json");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replacen('{', &format!("{{\n  \"history\": \"{}\",", "x".repeat(9000)), 1)).unwrap();
}

fn files(home: &Home) -> Vec<Vec<u8>> {
    [home.live(), home.dir.join(".claude.json")].map(|f| fs::read(f).unwrap()).to_vec()
}

fn temp_files(home: &Home) -> usize {
    [".", ".claude", ".local/share/altctl/claude", ".local/state/altctl/claude"]
        .iter()
        .flat_map(|d| fs::read_dir(home.dir.join(d)).unwrap().flatten())
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
        .count()
}

#[test]
fn a_config_that_cannot_be_written_undoes_the_switch() {
    let home = Home::new(&ALL);
    large_config(&home);
    let before = files(&home);
    let out = limited(&home, 8, false, &["switch", "ann"]);
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(said.contains(".claude.json: File too large") && !said.contains("already changed"), "{said}");
    assert_eq!(files(&home), before);
    assert_eq!(temp_files(&home), 0);
    home.check();
    home.ok(&["switch", "ann"]);
    home.check();
}

#[test]
fn a_full_disk_spends_no_token() {
    for command in [["switch", "ann"], ["run", "--once"]] {
        let home = Home::new(&ALL);
        // A round before the disk is full, so that the first thing to write is the renewed login.
        home.server.with(|w| w.usage.extend(["ann", "bob"].map(|n| (n.to_string(), (0.0, 20.0)))));
        home.ok(&["run", "--once"]);
        fs::remove_file(home.dir.join(".local/state/altctl/claude/readings.json")).unwrap();
        home.write_stored("ann", &login("ann", 1, -5));
        home.write_stored("bob", &login("bob", 1, -5));
        let before = files(&home);
        assert!(!limited(&home, 0, false, &command).status.success());
        assert_eq!(home.server.with(|w| w.renewals), 0, "{command:?} spent a token that it cannot replace");
        assert_eq!(files(&home), before);
        home.check();
    }
}

#[test]
fn a_death_in_the_middle_of_a_write_leaves_whole_files() {
    for blocks in [0, 1, 2, 8] {
        let home = Home::new(&ALL);
        large_config(&home);
        limited(&home, blocks, true, &["switch", "ann"]);
        home.age_locks();
        home.ok(&["switch", "bob"]);
        home.check();
        assert_eq!(temp_files(&home), 0, "half a file with a token stays behind");
    }
}

#[test]
fn it_removes_only_its_own_leftovers() {
    let home = Home::new(&ALL);
    let names = [".credentials.json.tmp.12345678", ".credentials.json.tmp.altctl-1", ".credentials.json.tmp.altctl-999999999"];
    let paths = names.map(|n| home.dir.join(".claude").join(n));
    paths.iter().for_each(|p| fs::write(p, "x").unwrap());
    home.ok(&["switch", "ann"]);
    assert_eq!(paths.map(|p| p.exists()), [true, true, false], "of Claude Code, of a process that lives, of a dead one");
}

#[test]
fn a_death_at_any_moment_loses_no_login() {
    let home = Home::new(&ALL);
    let start = Instant::now();
    home.ok(&["switch", "ann"]);
    let whole = start.elapsed().as_micros() as u64;
    let mut cut = 0;
    for i in 0..90u64 {
        let mut child = home.command(&["switch", ALL[i as usize % 3]]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        thread::sleep(Duration::from_micros(whole * (i % 30) / 24));
        cut += u32::from(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
        home.age_locks();
        home.run(&["run", "--once"]);
        home.locks().iter().for_each(|l| fs::remove_dir(l).unwrap());
        home.check();
    }
    assert!(cut > 20, "only {cut} were still running when they were killed");
}

#[test]
fn a_slow_server_keeps_nobody_waiting_for_a_lock() {
    let home = Home::new(&["own", "ann"]);
    home.write_stored("ann", &login("ann", 1, -5));
    home.server.with(|w| w.fault = Fault::Slow);
    home.ok(&["switch", "ann"]);
    assert_eq!(home.server.with(|w| w.renewals), 1);
    home.check();
}
