//! `orphan-cli.test.ts`.

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use marvin_base::paths::DataDir;
use marvin_turns::reaper::{
    ENGINE_CHILD_ENV, Remembered, Row, Tab, descendants, environment_words, list, marker,
    parse_rows, stop_leftovers, stop_leftovers_telling, tab_programs, take_stopped_note, watch,
};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

#[test]
fn rows_with_a_spaced_path_and_a_one_digit_day() {
    let rows =
        parse_rows("  501   900     1 Mon Dec  7 03:45:18 2026     /Users/a b/claude\n junk\n");
    assert_eq!(
        rows,
        [Row {
            uid: 501,
            pid: 900,
            ppid: 1,
            started: "Mon Dec  7 03:45:18 2026".into(),
            path: "/Users/a b/claude".into(),
        }]
    );
}

#[test]
fn an_argument_is_never_an_environment_variable() {
    let command = "/x/claude -p MARVIN_ENGINE_CHILD=fake\n";
    assert_eq!(
        environment_words(command, "/x/claude -p MARVIN_ENGINE_CHILD=fake HOME=/h"),
        Some(vec!["HOME=/h"])
    );
    assert_eq!(environment_words(command, "/something/else A=1"), None);
    assert_eq!(environment_words("", "A=1"), None);
}

#[test]
fn a_marker_of_this_data_folders_own() {
    assert_ne!(marker(&DataDir("/a".into())), marker(&DataDir("/b".into())));
    assert_eq!(marker(&DataDir("/a".into())).len(), 16);
}

fn row(pid: i32, ppid: i32, started: &str) -> Row {
    Row {
        uid: 501,
        pid,
        ppid,
        started: started.into(),
        path: "p".into(),
    }
}

#[test]
fn descendants_are_remembered_once_and_by_start_time() {
    let rows = [
        row(30, 20, "c"),
        row(10, 1, "a"),
        row(20, 10, "b"),
        row(40, 1, "d"),
    ];
    let program = HashSet::from([10]);
    let below: Vec<i32> = descendants(&rows, &program).iter().map(|r| r.pid).collect();
    assert_eq!(below, [20, 30]);
    let mut remembered = Remembered::default();
    assert_eq!(remembered.note(&rows, &program), ["20\tb\n", "30\tc\n"]);
    assert!(remembered.note(&rows, &program).is_empty());
}

/// Not a test: a process for the tests below, whose environment `ps` shows.
#[test]
#[expect(clippy::zombie_processes, reason = "the orphan is the point")]
fn helper_process() {
    let Ok(role) = std::env::var("REAPER_HELPER") else {
        return;
    };
    if role == "parent" {
        // Leaves a marked child behind, and a command of the child's own.
        let child = helper("child")
            .stdout(Stdio::null())
            .spawn()
            .expect("child");
        println!("pid {}", child.id());
        return;
    }
    if role == "child" {
        let mut command = Command::new("/bin/sleep").arg("60").spawn().expect("sleep");
        let _ = command.wait();
    }
    std::thread::sleep(Duration::from_secs(60));
}

fn helper(role: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("exe"));
    command
        .args(["helper_process", "--exact", "--nocapture"])
        .env("REAPER_HELPER", role);
    command
}

/// A helper whose parent is gone.
fn orphan(marker: &str) -> i32 {
    let mut parent = helper("parent")
        .env(ENGINE_CHILD_ENV, marker)
        .env("MARVIN_SESSION_ID", "tab-1")
        .stdout(Stdio::piped())
        .spawn()
        .expect("parent");
    let out = parent.stdout.take().expect("stdout");
    let pid = BufReader::new(out)
        .lines()
        .map_while(Result::ok)
        .find_map(|l| l.split("pid ").nth(1).and_then(|p| p.trim().parse().ok()))
        .expect("pid");
    parent.wait().expect("parent");
    until(|| list().iter().any(|r| r.pid == pid && r.ppid == 1));
    pid
}

fn alive(pid: i32) -> bool {
    kill(Pid::from_raw(pid), None).is_ok()
}

fn until(mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_marked_orphan_and_its_commands_stop_and_nothing_else() {
    let ours = format!("test-{}", std::process::id());
    let other_engine = orphan("someone-else");
    let mut parented = helper("leaf")
        .env(ENGINE_CHILD_ENV, &ours)
        .stdout(Stdio::null())
        .spawn()
        .expect("parented");
    let left = orphan(&ours);
    let command = |pid: i32| {
        list()
            .into_iter()
            .find(|r| r.ppid == pid && r.path.ends_with("sleep"))
            .map(|r| r.pid)
    };
    until(|| command(left).is_some() && command(other_engine).is_some());
    let (mine, theirs) = (
        command(left).expect("command"),
        command(other_engine).expect("command"),
    );

    let (stopped, signalled) = stop_leftovers(&ours, &Remembered::default());
    signalled.finish(Duration::from_secs(2));

    let session = stopped
        .iter()
        .find(|s| s.pid == left)
        .and_then(|s| s.session.clone());
    assert_eq!(session.as_deref(), Some("tab-1"));
    assert!(
        stopped.iter().any(|s| s.pid == mine),
        "its command, which shows no environment"
    );
    until(|| !alive(left) && !alive(mine));
    let parented_pid = i32::try_from(parented.id()).expect("pid");
    assert!(alive(other_engine) && alive(theirs) && alive(parented_pid));

    let _ = parented.kill();
    let _ = parented.wait();
    for pid in [other_engine, theirs] {
        let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
    }
}

/// A start that follows at once reads the note as soon as it sees the program
/// dying, so the note has to be there before the program is told to stop.
#[test]
fn the_sessions_are_told_while_their_programs_still_run() {
    let ours = format!("test-told-{}", std::process::id());
    let left = orphan(&ours);
    let mut told = None;

    let (_, signalled) = stop_leftovers_telling(&ours, &Remembered::default(), |sessions| {
        std::thread::sleep(Duration::from_millis(200));
        told = Some((sessions, alive(left)));
    });
    signalled.finish(Duration::from_secs(2));

    assert_eq!(told, Some((HashSet::from(["tab-1".to_string()]), true)));
    until(|| !alive(left));
}

#[test]
fn the_watchdog_leaves_the_next_start_the_sessions_it_stopped_once() {
    let folder = std::env::temp_dir().join(format!("reaper-note-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("folder");
    let data = DataDir(folder.clone());
    let left = orphan(&marker(&data));

    watch(&b""[..], &data);

    until(|| !alive(left));
    assert_eq!(
        take_stopped_note(&data),
        HashSet::from(["tab-1".to_string()])
    );
    assert!(take_stopped_note(&data).is_empty());
    let _ = std::fs::remove_dir_all(folder);
}

/// A program of a tab is one below the tab's `claude`, or a job this process
/// started for it. Nothing else can be ended here, whatever its name.
#[test]
fn only_what_a_tab_started_is_a_program_of_it() {
    let tab = |session: &str| Tab {
        project: "p".into(),
        session: session.into(),
    };
    // Stands for `claude`: a shell with a program that has one of its own.
    let start = |text: &str| {
        Command::new("/bin/sh")
            .args(["-c", text])
            .stdout(Stdio::null())
            .spawn()
            .expect("sh")
    };
    let mut claude = start("/bin/sh -c 'sleep 60 & sleep 61; true'; true");
    let mut job = start("sleep 62; true");
    let mut other = start("sleep 63; true");
    let pid = |c: &std::process::Child| i32::try_from(c.id()).expect("pid");
    let _own = marvin_turns::reaper::own(claude.id(), tab("tab-1"));
    let of = |pid: i32| -> Vec<i32> {
        let rows = list();
        descendants(&rows, &HashSet::from([pid]))
            .iter()
            .map(|r| r.pid)
            .collect()
    };
    until(|| of(pid(&claude)).len() == 3 && of(pid(&job)).len() == 1);
    until(|| of(pid(&other)).len() == 1);
    // A pid that is not a child of this process is nobody's job.
    let stranger = std::os::unix::process::parent_id();
    let jobs = [
        (pid(&job), tab("tab-2")),
        (i32::try_from(stranger).expect("pid"), tab("tab-3")),
    ];
    let found = tab_programs(&jobs).expect("sizes");
    let told: Vec<(i32, &str)> = found
        .iter()
        .map(|p| (p.pid(), p.tab.session.as_str()))
        .collect();
    let below = of(pid(&claude));
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told.contains(&(pid(&job), "tab-2")));
    let one = found.iter().find(|p| p.tab.session == "tab-1").expect("it");
    assert!(below.contains(&one.pid()) && one.pid() != pid(&claude));
    // A shell and two sleeps, together.
    assert!(one.bytes > 1024 * 1024, "{}", one.bytes);

    assert!(one.stop(Duration::from_secs(5)));
    until(|| below.iter().all(|p| !list().iter().any(|r| r.pid == *p)));
    assert!(alive(pid(&other)) && alive(pid(&job)));
    assert!(
        claude.wait().expect("claude").success(),
        "it was not touched"
    );
    // Once more, on what is gone.
    assert!(!one.stop(Duration::from_secs(1)));
    for child in [&mut job, &mut other] {
        for p in of(pid(child)) {
            let _ = kill(Pid::from_raw(p), Signal::SIGTERM);
        }
        let _ = child.wait();
    }
}
