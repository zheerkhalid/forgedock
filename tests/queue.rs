//! The install queue with a fake runner: order, one at a time, failures do
//! not stop the rest, cancelling waiting items, and items added while it runs.

use forgedock::queue::{self, Op, Queue, Reporter, Runner, Scope, Shared, Stage};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Records the order items ran in and how many ran at once; fails the ids
/// it is told to; can wait on a gate so a test can act mid-run.
#[derive(Default)]
struct Fake {
    order: Mutex<Vec<String>>,
    now: AtomicUsize,
    most: AtomicUsize,
    fail: Vec<String>,
    gate: Option<Arc<(Mutex<bool>, std::sync::Condvar)>>,
    started: AtomicUsize,
    /// Stay in the download until told to stop.
    download: bool,
}

impl Runner<String> for Fake {
    fn run(
        &self,
        id: &String,
        _op: Op,
        progress: &AtomicU64,
        stop: &AtomicBool,
        report: &Reporter<'_, String>,
    ) -> Result<String, String> {
        let n = self.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(n, Ordering::SeqCst);
        self.started.fetch_add(1, Ordering::SeqCst);
        self.order.lock().unwrap().push(id.clone());
        report.total(100);
        progress.store(50, Ordering::Relaxed);
        if self.download {
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.now.fetch_sub(1, Ordering::SeqCst);
            return Err("stopped".into());
        }
        if self.gate.is_some() {
            report.stage(Stage::Installing);
        }
        if let Some(gate) = &self.gate {
            let (lock, cv) = &**gate;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = cv.wait(open).unwrap();
            }
        }
        report.stage(Stage::Verifying);
        std::thread::sleep(Duration::from_millis(5));
        report.stage(Stage::Installing);
        std::thread::sleep(Duration::from_millis(5));
        self.now.fetch_sub(1, Ordering::SeqCst);
        if self.fail.contains(id) {
            Err(format!("{id} failed on purpose"))
        } else {
            Ok(format!("{id} ok"))
        }
    }
}

fn queue_of(ids: &[&str]) -> Shared<String> {
    let mut q = Queue::default();
    for id in ids {
        assert!(q.add(
            Scope::Forge,
            id,
            &id.to_uppercase(),
            Op::Install,
            false,
            id.to_string()
        ));
    }
    Arc::new(Mutex::new(q))
}

fn run_worker(shared: &Shared<String>, fake: &Arc<Fake>) -> Option<std::thread::JoinHandle<()>> {
    if !shared.lock().unwrap().claim_worker() {
        return None;
    }
    let shared = shared.clone();
    let fake = fake.clone();
    Some(std::thread::spawn(move || {
        queue::work(&shared, &*fake, &|| {})
    }))
}

#[test]
fn runs_in_order_one_at_a_time() {
    let shared = queue_of(&["a", "b", "c", "d"]);
    let fake = Arc::new(Fake::default());
    let w = run_worker(&shared, &fake).unwrap();
    // A second worker is refused while the first runs.
    assert!(run_worker(&shared, &fake).is_none());
    w.join().unwrap();
    assert_eq!(*fake.order.lock().unwrap(), vec!["a", "b", "c", "d"]);
    assert_eq!(fake.most.load(Ordering::SeqCst), 1, "never two at once");
    let q = shared.lock().unwrap();
    assert!(q.finished());
    assert_eq!(q.summary().done, 4);
    assert_eq!(q.items[0].stage, Stage::Done("a ok".into()));
    assert_eq!(q.items[0].total, 100);
    assert_eq!(q.items[0].fraction(), Some(0.5));
}

#[test]
fn a_failure_does_not_stop_the_rest() {
    let shared = queue_of(&["a", "b", "c"]);
    let fake = Arc::new(Fake {
        fail: vec!["b".into()],
        ..Default::default()
    });
    run_worker(&shared, &fake).unwrap().join().unwrap();
    assert_eq!(*fake.order.lock().unwrap(), vec!["a", "b", "c"]);
    let q = shared.lock().unwrap();
    assert_eq!(
        q.items[1].stage,
        Stage::Failed("b failed on purpose".into())
    );
    assert_eq!(q.items[2].stage, Stage::Done("c ok".into()));
    let s = q.summary();
    assert_eq!((s.done, s.failed, s.cancelled), (2, 1, 0));
}

#[test]
fn waiting_items_can_be_cancelled_while_one_runs() {
    let shared = queue_of(&["a", "b", "c", "d"]);
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let fake = Arc::new(Fake {
        gate: Some(gate.clone()),
        ..Default::default()
    });
    let w = run_worker(&shared, &fake).unwrap();
    while fake.started.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(2));
    }
    {
        let mut q = shared.lock().unwrap();
        // "a" is running: it cannot be cancelled; "c" is waiting: it can.
        assert_eq!(q.current().map(|i| i.id.as_str()), Some("a"));
        assert!(!q.cancel(Scope::Forge, "a"));
        assert!(q.cancel(Scope::Forge, "c"));
        assert!(q.busy());
    }
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    w.join().unwrap();
    assert_eq!(*fake.order.lock().unwrap(), vec!["a", "b", "d"]);
    let q = shared.lock().unwrap();
    assert_eq!(q.items[2].stage, Stage::Cancelled);
    assert_eq!(q.summary().cancelled, 1);
    assert!(q.finished());
}

#[test]
fn a_download_can_be_cancelled_and_the_next_one_starts() {
    let shared = queue_of(&["a", "b"]);
    let fake = Arc::new(Fake {
        download: true,
        ..Default::default()
    });
    let w = run_worker(&shared, &fake).unwrap();
    while fake.started.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(shared.lock().unwrap().cancel(Scope::Forge, "a"));
    while fake.started.load(Ordering::SeqCst) == 1 {
        std::thread::sleep(Duration::from_millis(2));
    }
    // Closing ForgeDock stops the download that is running.
    shared.lock().unwrap().stop_all();
    w.join().unwrap();
    let q = shared.lock().unwrap();
    assert_eq!(q.items[0].stage, Stage::Cancelled);
    assert_eq!(q.items[1].stage, Stage::Cancelled);
    assert!(!q.has_worker());
}

#[test]
fn cancel_all_waiting_stops_after_the_current_one() {
    let shared = queue_of(&["a", "b", "c"]);
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let fake = Arc::new(Fake {
        gate: Some(gate.clone()),
        ..Default::default()
    });
    let w = run_worker(&shared, &fake).unwrap();
    while fake.started.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(shared.lock().unwrap().cancel_waiting(), 2);
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    w.join().unwrap();
    assert_eq!(*fake.order.lock().unwrap(), vec!["a"]);
    let s = shared.lock().unwrap().summary();
    assert_eq!((s.done, s.cancelled), (1, 2));
}

#[test]
fn items_added_while_running_are_taken_by_the_same_worker() {
    let shared = queue_of(&["a"]);
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let fake = Arc::new(Fake {
        gate: Some(gate.clone()),
        ..Default::default()
    });
    let w = run_worker(&shared, &fake).unwrap();
    while fake.started.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(2));
    }
    {
        let mut q = shared.lock().unwrap();
        assert!(q.add(Scope::Other, "b", "B", Op::Update, true, "b".into()));
        // "a" is already in progress: not added twice.
        assert!(!q.add(Scope::Forge, "a", "A", Op::Install, false, "a".into()));
        assert!(!q.claim_worker(), "the running worker takes it");
    }
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    w.join().unwrap();
    assert_eq!(*fake.order.lock().unwrap(), vec!["a", "b"]);
    let mut q = shared.lock().unwrap();
    assert!(!q.has_worker());
    assert!(q.items[1].own_window);
    // Once ended, the same app may be queued again; a new worker is needed.
    assert!(q.add(Scope::Forge, "a", "A", Op::Update, false, "a".into()));
    assert!(q.claim_worker());
}

#[test]
fn stop_ends_the_worker_before_the_next_item() {
    let shared = queue_of(&["a", "b"]);
    shared.lock().unwrap().stop.store(true, Ordering::Relaxed);
    let fake = Arc::new(Fake::default());
    run_worker(&shared, &fake).unwrap().join().unwrap();
    assert!(fake.order.lock().unwrap().is_empty());
    assert!(!shared.lock().unwrap().has_worker());
}

#[test]
fn a_setup_without_a_published_checksum_is_refused() {
    use forgedock::batch::{ForgeJob, Payload, Worker};
    let root = std::env::temp_dir().join(format!("forgedock-nosum-{}", std::process::id()));
    let app = forgedock::catalog::Catalog::embedded().apps[0].clone();
    let job = ForgeJob {
        asset: forgedock::github::Asset {
            name: "X-Setup.exe".into(),
            // Refused before anything is contacted.
            url: "https://invalid.invalid/X-Setup.exe".into(),
            size: 8,
            sha256: None,
        },
        repo: "x".into(),
        app,
        quiet: true,
        tasks: None,
        want: None,
        exe: None,
    };
    let mut q = Queue::default();
    let payload = Payload::Forge(Box::new(job));
    assert!(q.add(Scope::Forge, "x", "X", Op::Install, false, payload));
    assert!(q.claim_worker());
    let shared = Arc::new(Mutex::new(q));
    let worker = Worker {
        installers: root.join("downloads"),
        logs: root.join("logs"),
        apps_root: root.join("apps"),
    };
    queue::work(&shared, &worker, &|| {});
    let stage = shared.lock().unwrap().items[0].stage.clone();
    assert!(
        matches!(&stage, Stage::Failed(why) if why.contains("SHA-256")),
        "{stage:?}"
    );
    assert!(!root.exists());
}
