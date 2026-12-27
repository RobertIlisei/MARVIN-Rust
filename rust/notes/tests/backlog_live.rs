//! `backlog-live.test.ts`, case by case. The original's fake timers are the
//! hub's `clock`; its fake watcher is the `watcher` option.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use common::*;
use marvin_notes::backlog::live::*;
use marvin_notes::backlog::{self, Status, UpdateFields};

fn item(status: &str, blocked: bool, name: &str) -> String {
    format!(
        "---\nid: {name}\ntitle: {name}\nstatus: {status}\nseverity: med\nkind: bug\nblocked: {blocked}\nblockedOn: \nsessionId: s\ncreated: 2026-11-01T00:00:00Z\nupdated: 2026-11-01T00:00:00Z\n---\n\nbody {name}\n"
    )
}

/// A project with an empty backlog folder.
fn fresh() -> Project {
    let p = project();
    std::fs::create_dir_all(p.dir().join(".marvin/backlog")).expect("dirs");
    p
}

fn dir(p: &Project) -> PathBuf {
    p.dir().join(".marvin/backlog")
}

fn put(p: &Project, name: &str, content: String) {
    std::fs::write(dir(p).join(name), content).expect("write");
}

fn counts(change: impl FnOnce(&mut Counts)) -> Counts {
    let mut c = Counts::default();
    change(&mut c);
    c.active = c.provisional + c.open + c.doing;
    c
}

#[test]
fn counts_every_status_the_blocked_flag_and_the_active_total() {
    let c = counts_from_rows([
        ("provisional", false),
        ("open", true),
        ("open", false),
        ("doing", false),
        ("done", false),
        ("dismissed", true),
    ]);
    assert_eq!(
        c,
        Counts {
            provisional: 1,
            open: 2,
            doing: 1,
            done: 1,
            dismissed: 1,
            blocked: 2,
            active: 4
        }
    );
}

#[test]
fn reads_an_unknown_status_as_open() {
    assert_eq!(counts_from_rows([("weird", false)]).open, 1);
}

fn count(counter: &Counter, p: &Project) -> Counts {
    counter.scan(p.dir()).counts
}

#[test]
fn agrees_with_the_stores_own_list_on_a_mixed_directory() {
    let p = fresh();
    park(&p, "first thing");
    park(&p, "second thing");
    add(
        &p,
        backlog::AddInput {
            provisional: true,
            ..input("third thing")
        },
    )
    .expect("add");
    backlog::set_backlog_status(p.dir(), "second-thing", Status::Done, None, None).expect("done");
    let items = backlog::list_backlog(p.dir(), Some("all"));
    let got = count(&Counter::default(), &p);
    assert_eq!(
        got,
        counts_from_rows(items.iter().map(|i| (i.status.as_str(), i.blocked)))
    );
    assert_eq!(got.active, 2);
}

#[test]
fn re_reads_only_files_that_moved() {
    let p = fresh();
    put(&p, "a.md", item("open", false, "a"));
    put(&p, "b.md", item("open", false, "b"));
    let counter = Counter::default();
    assert_eq!(count(&counter, &p).open, 2);
    put(&p, "a.md", item("done", false, "a"));
    let file = std::fs::File::options()
        .write(true)
        .open(dir(&p).join("a.md"))
        .expect("open");
    file.set_modified(std::time::SystemTime::now() + Duration::from_secs(5))
        .expect("mtime");
    let after = count(&counter, &p);
    assert_eq!((after.open, after.done), (1, 1));
}

#[test]
fn drops_a_deleted_file_and_ignores_other_entries() {
    let p = fresh();
    put(&p, "a.md", item("open", false, "a"));
    put(&p, "notes.txt", item("open", false, "t"));
    p.write("outside.md", &item("open", false, "o"));
    std::os::unix::fs::symlink(p.dir().join("outside.md"), dir(&p).join("link.md")).expect("link");
    let counter = Counter::default();
    assert_eq!(count(&counter, &p).open, 1);
    std::fs::remove_file(dir(&p).join("a.md")).expect("rm");
    assert_eq!(count(&counter, &p), Counts::default());
}

#[test]
fn answers_zeroes_without_a_backlog_directory() {
    let p = project();
    assert_eq!(count(&Counter::default(), &p), Counts::default());
}

#[test]
fn does_not_follow_a_symlinked_backlog_directory() {
    let p = project();
    let elsewhere = tempfile::tempdir().expect("temp");
    std::fs::write(elsewhere.path().join("z.md"), item("open", false, "z")).expect("write");
    std::fs::create_dir_all(p.dir().join(".marvin")).expect("dirs");
    std::os::unix::fs::symlink(elsewhere.path(), dir(&p)).expect("link");
    assert_eq!(count(&Counter::default(), &p), Counts::default());
}

// ── The debounced signal, on a clock the test moves ─────────────────────────

type Seen = Arc<Mutex<Vec<Change>>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().expect("lock")
}

#[derive(Clone, Default)]
struct Clock(Arc<AtomicU64>);

impl Clock {
    fn option(&self) -> Option<Box<dyn Fn() -> u64 + Send + Sync>> {
        let now = self.0.clone();
        Some(Box::new(move || now.load(Ordering::SeqCst)))
    }
    fn advance(&self, hub: &Hub, ms: u64) {
        let target = self.0.load(Ordering::SeqCst) + ms;
        while let Some(due) = hub.next_due().filter(|due| *due <= target) {
            self.0.fetch_max(due, Ordering::SeqCst);
            hub.run_due();
        }
        self.0.store(target, Ordering::SeqCst);
    }
}

fn recorder(seen: &Seen) -> impl Fn(&Change) + Send + Sync + 'static + use<> {
    let seen = seen.clone();
    move |c| lock(&seen).push(c.clone())
}

fn subscribe(hub: &Hub, dir: &str) -> Seen {
    let seen = Seen::default();
    hub.subscribe(dir, recorder(&seen));
    seen
}

fn active(seen: &Seen) -> Vec<usize> {
    lock(seen).iter().map(|c| c.counts.active).collect()
}

fn revisions(seen: &Seen) -> Vec<u64> {
    lock(seen).iter().map(|c| c.revision).collect()
}

fn len(seen: &Seen) -> usize {
    lock(seen).len()
}

/// A hub whose counts come from a list: every call reads as a new state.
fn live(list: Vec<Counts>) -> (Hub, Clock, Seen) {
    let clock = Clock::default();
    let n = AtomicUsize::new(0);
    let hub = Hub::new(Options {
        debounce_ms: 300,
        max_wait_ms: 1500,
        scan: Some(Box::new(move |_| {
            let i = n.fetch_add(1, Ordering::SeqCst);
            Ok(Scan {
                counts: list
                    .get(i.min(list.len().saturating_sub(1)))
                    .copied()
                    .unwrap_or_default(),
                signature: format!("injected-{i}"),
            })
        })),
        clock: clock.option(),
        ..Options::default()
    });
    let seen = subscribe(&hub, "/p");
    (hub, clock, seen)
}

#[test]
fn coalesces_a_burst_into_one_signal() {
    let (hub, clock, seen) = live(vec![counts(|c| c.open = 3)]);
    for _ in 0..10 {
        hub.note_write("/p");
        clock.advance(&hub, 20);
    }
    assert_eq!(len(&seen), 0);
    clock.advance(&hub, 400);
    assert_eq!(active(&seen), [3]);
    clock.advance(&hub, 5000);
    assert_eq!(len(&seen), 1);
}

#[test]
fn a_steady_stream_cannot_postpone_past_the_max_wait() {
    let (hub, clock, seen) = live(vec![]);
    for _ in 0..40 {
        hub.note_write("/p");
        clock.advance(&hub, 100);
    }
    assert!((2..=4).contains(&len(&seen)), "{}", len(&seen));
}

#[test]
fn numbers_the_signals() {
    let (hub, clock, seen) = live(vec![]);
    for _ in 0..2 {
        hub.note_write("/p");
        clock.advance(&hub, 400);
    }
    assert_eq!(revisions(&seen), [1, 2]);
    assert!(lock(&seen).iter().all(|c| c.reason == "change"));
}

#[test]
fn keeps_projects_apart() {
    let (hub, clock, seen) = live(vec![]);
    hub.note_write("/other");
    clock.advance(&hub, 1000);
    assert_eq!(len(&seen), 0);
}

#[test]
fn a_write_during_the_count_is_not_lost() {
    let clock = Clock::default();
    let (started_tx, started) = std::sync::mpsc::channel::<()>();
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let calls = AtomicUsize::new(0);
    let hub = Hub::new(Options {
        debounce_ms: 100,
        max_wait_ms: 1000,
        scan: Some(Box::new(move |_| {
            let i = calls.fetch_add(1, Ordering::SeqCst);
            if i == 0 {
                started_tx.send(()).expect("send");
                lock(&gate).recv().expect("gate");
            }
            Ok(Scan {
                counts: counts(|c| c.open = if i == 0 { 1 } else { 2 }),
                signature: format!("injected-{i}"),
            })
        })),
        clock: clock.option(),
        ..Options::default()
    });
    let seen = subscribe(&hub, "/p");
    hub.note_write("/p");
    std::thread::scope(|s| {
        s.spawn(|| clock.advance(&hub, 150));
        started.recv().expect("flush started");
        hub.note_write("/p");
        release.send(()).expect("release");
    });
    clock.advance(&hub, 500);
    assert_eq!(active(&seen).last(), Some(&2));
}

#[test]
fn stays_quiet_when_the_count_cannot_be_read() {
    let clock = Clock::default();
    let hub = Hub::new(Options {
        debounce_ms: 50,
        max_wait_ms: 500,
        scan: Some(Box::new(|_| Err("EIO".into()))),
        clock: clock.option(),
        ..Options::default()
    });
    let seen = subscribe(&hub, "/p");
    hub.note_write("/p");
    clock.advance(&hub, 300);
    assert_eq!(len(&seen), 0);
}

#[test]
fn answers_a_snapshot_without_a_revision_bump() {
    let (hub, _, _) = live(vec![counts(|c| c.open = 7)]);
    let snap = hub.snapshot("/p").expect("snapshot");
    assert_eq!(
        (snap.reason, snap.counts.active, snap.revision),
        ("snapshot", 7, 0)
    );
}

// ── One signal per change (fake clock, fake scan, fake watcher) ─────────────

#[derive(Clone)]
struct State {
    now: Arc<Mutex<Scan>>,
    calls: Arc<AtomicUsize>,
}

impl State {
    fn new() -> Self {
        State {
            now: Arc::new(Mutex::new(Scan {
                counts: counts(|c| c.open = 1),
                signature: "s1".into(),
            })),
            calls: Arc::default(),
        }
    }
    fn set(&self, signature: &str, change: impl FnOnce(&mut Counts)) {
        *lock(&self.now) = Scan {
            counts: counts(change),
            signature: signature.into(),
        };
    }
    fn option(&self) -> Option<marvin_notes::backlog::live::ScanFn> {
        let state = self.clone();
        Some(Box::new(move |_| {
            state.calls.fetch_add(1, Ordering::SeqCst);
            Ok(lock(&state.now).clone())
        }))
    }
}

struct Made {
    fire: OnEvent,
    fail: OnError,
    closed: Arc<AtomicBool>,
}

struct Handle(Arc<AtomicBool>);

impl WatchHandle for Handle {
    fn close(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

type Watchers = Arc<Mutex<Vec<Made>>>;

fn fake_watcher(made: &Watchers) -> Watcher {
    let made = made.clone();
    Box::new(move |_, fire, fail| {
        let closed = Arc::new(AtomicBool::new(false));
        lock(&made).push(Made {
            fire,
            fail,
            closed: closed.clone(),
        });
        Some(Box::new(Handle(closed)))
    })
}

struct Setup {
    hub: Hub,
    clock: Clock,
    state: State,
    made: Watchers,
    seen: Seen,
    snapshots: Seen,
    inode: Arc<Mutex<Option<u32>>>,
}

fn setup() -> Setup {
    let (clock, state, made) = (Clock::default(), State::new(), Watchers::default());
    let inode = Arc::new(Mutex::new(Some(1u32)));
    let now = inode.clone();
    let hub = Hub::new(Options {
        debounce_ms: 40,
        max_wait_ms: 200,
        health_ms: 60,
        scan: state.option(),
        watcher: Some(fake_watcher(&made)),
        inode: Some(Box::new(move |_| lock(&now).map(|i| i.to_string()))),
        clock: clock.option(),
    });
    let (seen, snapshots) = (Seen::default(), Seen::default());
    let (changes, firsts) = (seen.clone(), snapshots.clone());
    hub.attach("/p", move |c| {
        let list = if c.reason == "snapshot" {
            &firsts
        } else {
            &changes
        };
        lock(list).push(c.clone());
    });
    Setup {
        hub,
        clock,
        state,
        made,
        seen,
        snapshots,
        inode,
    }
}

impl Setup {
    fn advance(&self, ms: u64) {
        self.clock.advance(&self.hub, ms);
    }
    /// Fire an event on the `n`th watcher made.
    fn fire(&self, n: usize, name: Option<&str>) {
        let fire = lock(&self.made)[n].fire.clone();
        fire(name);
    }
    fn closed(&self, n: usize) -> bool {
        lock(&self.made)[n].closed.load(Ordering::SeqCst)
    }
    fn watchers(&self) -> usize {
        lock(&self.made).len()
    }
    fn set_inode(&self, i: Option<u32>) {
        *lock(&self.inode) = i;
    }
    fn watch(&self) -> Watch {
        self.hub.watch("/p")
    }
}

#[test]
fn attaching_tells_the_state_once_as_a_snapshot() {
    let s = setup();
    s.advance(500);
    assert_eq!(active(&s.snapshots), [1]);
    assert_eq!(len(&s.seen), 0);
}

#[test]
fn what_one_subscriber_knows_never_hides_a_change_from_another() {
    let s = setup();
    s.advance(10);
    s.state.set("s2", |c| c.open = 2);
    let b = Seen::default();
    s.hub.attach("/p", recorder(&b));
    s.hub.note_write("/p");
    s.advance(500);
    let told: Vec<(&str, usize)> = lock(&b)
        .iter()
        .map(|c| (c.reason, c.counts.active))
        .collect();
    assert_eq!(told, [("snapshot", 2)]);
    assert_eq!(active(&s.seen), [2]);
}

#[test]
fn a_store_write_the_watcher_also_sees_is_one_signal() {
    let s = setup();
    let _w = s.watch();
    s.state.set("s2", |c| (c.open, c.doing) = (1, 1));
    s.hub.note_write("/p");
    s.fire(0, Some("x.md"));
    s.advance(500);
    assert_eq!(active(&s.seen), [2]);
}

#[test]
fn two_events_for_one_write_are_one_signal() {
    let s = setup();
    let _w = s.watch();
    s.state.set("s2", |c| c.open = 2);
    s.fire(0, Some("m.md"));
    s.advance(51);
    s.fire(0, Some("m.md"));
    s.advance(500);
    assert_eq!(active(&s.seen), [2]);
}

#[test]
fn a_second_real_change_is_a_second_signal() {
    let s = setup();
    let _w = s.watch();
    s.state.set("s2", |c| c.open = 2);
    s.fire(0, Some("a.md"));
    s.advance(100);
    s.state.set("s3", |c| (c.open, c.done) = (1, 1));
    s.fire(0, Some("a.md"));
    s.advance(500);
    assert_eq!(active(&s.seen), [2, 1]);
    let last = lock(&s.seen).last().expect("one").counts;
    assert_eq!((last.open, last.done), (1, 1));
    assert_eq!(revisions(&s.seen), [2, 3]);
}

#[test]
fn an_edit_that_moves_no_count_is_still_a_change() {
    let s = setup();
    let _w = s.watch();
    s.state.set("s2", |c| c.open = 1);
    s.fire(0, Some("a.md"));
    s.advance(300);
    assert_eq!(len(&s.seen), 1);
}

#[test]
fn an_outside_edit_through_the_watcher_is_one_signal() {
    let s = setup();
    let _w = s.watch();
    s.state.set("s2", |c| (c.open, c.dismissed) = (1, 1));
    s.fire(0, Some("a.md"));
    s.fire(0, Some("a.md"));
    s.fire(0, None);
    s.advance(300);
    assert_eq!(len(&s.seen), 1);
    let c = lock(&s.seen)[0].counts;
    assert_eq!((c.open, c.dismissed, c.active), (1, 1, 1));
}

#[test]
fn names_that_are_not_items_never_signal() {
    let s = setup();
    let _w = s.watch();
    s.fire(0, Some("notes.txt"));
    s.fire(0, Some(".DS_Store"));
    s.advance(500);
    assert_eq!(len(&s.seen), 0);
}

#[test]
fn a_state_already_told_is_not_told_again() {
    let s = setup();
    s.state.set("s2", |c| c.open = 5);
    s.hub.note_write("/p");
    s.advance(300);
    s.hub.note_write("/p");
    s.advance(60_000);
    assert_eq!(len(&s.seen), 1);
}

#[test]
fn releasing_the_last_watch_closes_the_watcher_and_the_health_check() {
    let s = setup();
    let watch = s.watch();
    watch.release();
    assert!(s.closed(0));
    assert_eq!(s.hub.watched_count(), 0);
    s.advance(300);
    let calls = s.state.calls.load(Ordering::SeqCst);
    s.advance(5000);
    assert_eq!(s.watchers(), 1);
    assert_eq!(s.state.calls.load(Ordering::SeqCst), calls);
}

#[test]
fn a_failed_watcher_is_replaced_without_a_signal() {
    let s = setup();
    let _w = s.watch();
    let fail = lock(&s.made)[0].fail.clone();
    fail();
    assert!(s.closed(0));
    s.advance(300);
    assert_eq!(s.watchers(), 2);
    assert_eq!(len(&s.seen), 0);
}

/// A watched folder whose last signal left state `s2`.
fn signalled() -> (Setup, Watch) {
    let s = setup();
    let w = s.watch();
    s.state.set("s2", |c| c.open = 1);
    s.hub.note_write("/p");
    s.advance(300);
    (s, w)
}

#[test]
fn re_attaches_to_a_replaced_directory_and_says_nothing_when_unchanged() {
    let (s, _w) = signalled();
    assert_eq!(len(&s.seen), 1);
    s.set_inode(None);
    s.advance(70);
    s.set_inode(Some(2));
    s.advance(400);
    assert_eq!(s.watchers(), 2);
    assert!(s.closed(0));
    assert!(!s.closed(1));
    assert_eq!(len(&s.seen), 1);
}

#[test]
fn a_replaced_directory_with_other_contents_is_exactly_one_signal() {
    let (s, _w) = signalled();
    s.set_inode(None);
    s.advance(70);
    s.set_inode(Some(2));
    s.state.set("s3", |c| c.open = 3);
    s.advance(400);
    assert_eq!(len(&s.seen), 2);
    assert_eq!(active(&s.seen).last(), Some(&3));
    assert_eq!(revisions(&s.seen).last(), Some(&3));
}

#[test]
fn the_new_directorys_events_signal() {
    let s = setup();
    let _w = s.watch();
    s.set_inode(None);
    s.advance(70);
    s.set_inode(Some(2));
    s.advance(300);
    s.state.set("s9", |c| c.open = 9);
    s.fire(s.watchers() - 1, Some("m.md"));
    s.advance(300);
    assert_eq!(active(&s.seen).last(), Some(&9));
}

#[test]
fn a_directory_that_is_gone_is_counted_as_empty_and_told_once() {
    let (s, _w) = signalled();
    s.set_inode(None);
    s.state.set("s0", |_| {});
    s.advance(600);
    assert_eq!(active(&s.seen).last(), Some(&0));
    assert_eq!(len(&s.seen), 2);
}

// ── Real files and the real watcher: the final counts arrive ────────────────

/// The hub the store writes to is one per process.
static SERIAL: Mutex<()> = Mutex::new(());

fn quick(health_ms: u64) -> Hub {
    Hub::new(Options {
        debounce_ms: 30,
        max_wait_ms: 300,
        health_ms,
        ..Options::default()
    })
}

struct Installed(Hub, #[allow(dead_code)] MutexGuard<'static, ()>);

impl Drop for Installed {
    fn drop(&mut self) {
        set_hub(None);
    }
}

fn install(hub: Hub) -> Installed {
    let guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_hub(Some(hub.clone()));
    Installed(hub, guard)
}

fn until(seen: &Seen, ok: impl Fn(&Change) -> bool) -> Change {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if let Some(last) = lock(seen).last().filter(|c| ok(c)) {
            return last.clone();
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("no matching signal; saw {:?}", lock(seen));
}

fn path_of(p: &Path) -> &str {
    p.to_str().expect("utf-8")
}

#[test]
fn the_tool_path_signals_with_the_new_count() {
    let p = fresh();
    let h = install(quick(30_000));
    let seen = subscribe(&h.0, path_of(p.dir()));
    park(&p, "parked by a tool");
    let last = until(&seen, |c| c.counts.active == 1);
    assert_eq!(last.counts.open, 1);
}

#[test]
fn with_the_watcher_attached_tool_writes_end_on_the_right_counts() {
    let p = fresh();
    let h = install(quick(30_000));
    let _w = h.0.watch(path_of(p.dir()));
    let seen = subscribe(&h.0, path_of(p.dir()));
    park(&p, "parked with a watcher");
    backlog::set_backlog_status(p.dir(), "parked-with-a-watcher", Status::Done, None, None)
        .expect("done");
    let last = until(&seen, |c| c.counts.done == 1 && c.counts.active == 0);
    assert!(last.revision >= 1);
}

#[test]
fn a_hand_edit_arrives_with_no_tool() {
    let p = fresh();
    put(&p, "a.md", item("open", false, "a"));
    put(&p, "b.md", item("open", false, "b"));
    let hub = quick(30_000);
    hub.snapshot(path_of(p.dir())).expect("snapshot");
    let _w = hub.watch(path_of(p.dir()));
    let seen = subscribe(&hub, path_of(p.dir()));
    put(
        &p,
        "a.md",
        item("dismissed", false, "a-longer-id-so-size-moves"),
    );
    until(&seen, |c| c.counts.open == 1 && c.counts.dismissed == 1);
}

#[test]
fn files_appearing_from_outside_arrive() {
    let p = fresh();
    let hub = quick(30_000);
    let _w = hub.watch(path_of(p.dir()));
    let seen = subscribe(&hub, path_of(p.dir()));
    for n in ["p", "q", "r"] {
        put(&p, &format!("{n}.md"), item("provisional", false, n));
    }
    until(&seen, |c| c.counts.provisional == 3);
}

#[test]
fn a_recreated_directory_is_followed() {
    let p = fresh();
    put(&p, "a.md", item("open", false, "a"));
    let hub = quick(50);
    let _w = hub.watch(path_of(p.dir()));
    let seen = subscribe(&hub, path_of(p.dir()));
    std::fs::remove_dir_all(dir(&p)).expect("rm");
    std::fs::create_dir(dir(&p)).expect("mkdir");
    put(&p, "n.md", item("open", false, "n"));
    until(&seen, |c| c.counts.active == 1);
    std::thread::sleep(Duration::from_millis(300));
    put(&p, "m.md", item("open", false, "m"));
    until(&seen, |c| c.counts.active == 2);
}

#[test]
fn two_watchers_share_one_watch_and_the_last_release_closes_it() {
    let p = fresh();
    let hub = Hub::new(Options {
        debounce_ms: 40,
        max_wait_ms: 200,
        ..Options::default()
    });
    let first = hub.watch(path_of(p.dir()));
    let second = hub.watch(path_of(p.dir()));
    assert_eq!(hub.watched_count(), 1);
    first.release();
    assert_eq!(hub.watched_count(), 1);
    second.release();
    assert_eq!(hub.watched_count(), 0);
}

#[test]
fn note_backlog_write_feeds_the_installed_hub() {
    let p = fresh();
    let state = State::new();
    let h = install(Hub::new(Options {
        debounce_ms: 30,
        max_wait_ms: 300,
        scan: state.option(),
        ..Options::default()
    }));
    let seen = subscribe(&h.0, path_of(p.dir()));
    state.set("s2", |c| c.open = 4);
    note_backlog_write(p.dir());
    assert_eq!(until(&seen, |c| c.counts.active == 4).reason, "change");
}

#[test]
fn a_classification_edit_signals_too() {
    let p = fresh();
    park(&p, "to classify");
    let h = install(quick(30_000));
    let seen = subscribe(&h.0, path_of(p.dir()));
    let fields = UpdateFields {
        blocked: Some(true),
        blocked_on: text("legal"),
        ..UpdateFields::default()
    };
    backlog::update_backlog_item(p.dir(), "to-classify", &fields, 0).expect("update");
    until(&seen, |c| c.counts.blocked == 1);
}
