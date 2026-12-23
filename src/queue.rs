//! Installing several apps one after the other.
//!
//! The queue holds what was asked for, in order, and the state of each item.
//! One worker thread at a time takes the next waiting item, hands it to a
//! [`Runner`] and records the result; a failure is noted and the next item
//! starts. Setups therefore never run side by side. Waiting items and a
//! download can be cancelled; a setup that has started runs to its end.
//!
//! Everything here is plain data and logic; what an item actually does
//! (download, check, run a setup) is the runner's business, so the tests use
//! a fake runner.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// What is done to an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Install,
    Update,
}

/// Where an app comes from: the Forge catalogue or the other free apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    Forge,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    Waiting,
    Downloading,
    Verifying,
    Installing,
    /// Finished; a short note (`version 1.2.3`).
    Done(String),
    /// Did not finish; the reason in plain words.
    Failed(String),
    Cancelled,
}

impl Stage {
    pub fn is_final(&self) -> bool {
        matches!(self, Stage::Done(_) | Stage::Failed(_) | Stage::Cancelled)
    }
}

pub struct Item<P> {
    /// Unique in this queue; how the worker finds its item again.
    pub seq: u64,
    pub scope: Scope,
    pub id: String,
    pub name: String,
    pub op: Op,
    pub stage: Stage,
    /// Bytes downloaded so far, and the total when known (0: unknown).
    pub progress: Arc<AtomicU64>,
    pub total: u64,
    /// The installer shows its own windows (no documented quiet switch).
    pub own_window: bool,
    /// Stops the download. A setup that has started is not touched.
    pub cancel: Arc<AtomicBool>,
    pub payload: P,
}

impl<P> Item<P> {
    /// Download progress, 0.0 to 1.0, when the size is known.
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| {
            (self.progress.load(Ordering::Relaxed) as f32 / self.total as f32).clamp(0.0, 1.0)
        })
    }
}

/// How many items ended which way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub done: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub waiting: usize,
    pub running: usize,
}

pub struct Queue<P> {
    pub items: Vec<Item<P>>,
    /// A worker is taking items. Set and cleared only under the lock, together
    /// with the look for a waiting item, so an item added at any moment is
    /// either taken by the running worker or starts a new one.
    worker: bool,
    next_seq: u64,
    /// Set when ForgeDock closes: the download in progress stops.
    pub stop: Arc<AtomicBool>,
}

impl<P> Default for Queue<P> {
    fn default() -> Self {
        Queue {
            items: Vec::new(),
            worker: false,
            next_seq: 0,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub type Shared<P> = Arc<Mutex<Queue<P>>>;

impl<P> Queue<P> {
    /// Adds an item at the end. An app already waiting or in progress is not
    /// added twice; returns whether it was added.
    pub fn add(
        &mut self,
        scope: Scope,
        id: &str,
        name: &str,
        op: Op,
        own_window: bool,
        payload: P,
    ) -> bool {
        if self.contains_active(scope, id) {
            return false;
        }
        // Tried again: the earlier result makes room for the new one.
        self.items.retain(|i| !(i.scope == scope && i.id == id));
        self.next_seq += 1;
        self.items.push(Item {
            seq: self.next_seq,
            scope,
            id: id.to_string(),
            name: name.to_string(),
            op,
            stage: Stage::Waiting,
            progress: Arc::new(AtomicU64::new(0)),
            total: 0,
            own_window,
            cancel: Arc::new(AtomicBool::new(false)),
            payload,
        });
        true
    }

    /// Waiting or in progress.
    pub fn contains_active(&self, scope: Scope, id: &str) -> bool {
        self.items
            .iter()
            .any(|i| i.scope == scope && i.id == id && !i.stage.is_final())
    }

    pub fn get(&self, scope: Scope, id: &str) -> Option<&Item<P>> {
        self.items
            .iter()
            .rev()
            .find(|i| i.scope == scope && i.id == id)
    }

    /// Cancels a waiting item, or stops one that is still downloading. A setup
    /// that has started is not touched.
    pub fn cancel(&mut self, scope: Scope, id: &str) -> bool {
        let Some(item) = self
            .items
            .iter_mut()
            .find(|i| i.scope == scope && i.id == id && !i.stage.is_final())
        else {
            return false;
        };
        match item.stage {
            Stage::Waiting => item.stage = Stage::Cancelled,
            // The worker notices and ends the item.
            Stage::Downloading => item.cancel.store(true, Ordering::Relaxed),
            _ => return false,
        }
        true
    }

    /// ForgeDock closes: no further item starts and the download stops.
    pub fn stop_all(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for i in &self.items {
            i.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Cancels every waiting item.
    pub fn cancel_waiting(&mut self) -> usize {
        let mut n = 0;
        for i in self.items.iter_mut().filter(|i| i.stage == Stage::Waiting) {
            i.stage = Stage::Cancelled;
            n += 1;
        }
        n
    }

    pub fn summary(&self) -> Summary {
        let mut s = Summary::default();
        for i in &self.items {
            match i.stage {
                Stage::Done(_) => s.done += 1,
                Stage::Failed(_) => s.failed += 1,
                Stage::Cancelled => s.cancelled += 1,
                Stage::Waiting => s.waiting += 1,
                _ => s.running += 1,
            }
        }
        s
    }

    /// Something is waiting or running: ForgeDock must not restart now.
    pub fn busy(&self) -> bool {
        self.worker || self.items.iter().any(|i| !i.stage.is_final())
    }

    /// Every item has ended (and there was at least one).
    pub fn finished(&self) -> bool {
        !self.items.is_empty() && !self.busy()
    }

    /// The item being worked on.
    pub fn current(&self) -> Option<&Item<P>> {
        self.items
            .iter()
            .find(|i| !i.stage.is_final() && i.stage != Stage::Waiting)
    }

    /// Removes the ended items (the "Close" of the summary).
    pub fn clear_finished(&mut self) {
        self.items.retain(|i| !i.stage.is_final());
    }

    fn by_seq(&mut self, seq: u64) -> Option<&mut Item<P>> {
        self.items.iter_mut().find(|i| i.seq == seq)
    }

    /// Claims the worker role; false when a worker is already running.
    pub fn claim_worker(&mut self) -> bool {
        if self.worker {
            return false;
        }
        self.worker = true;
        true
    }

    pub fn has_worker(&self) -> bool {
        self.worker
    }
}

/// Lets a runner say what an item is doing.
pub struct Reporter<'a, P> {
    shared: &'a Shared<P>,
    seq: u64,
}

impl<P> Reporter<'_, P> {
    pub fn stage(&self, stage: Stage) {
        if let Ok(mut q) = self.shared.lock() {
            if let Some(i) = q.by_seq(self.seq) {
                i.stage = stage;
            }
        }
    }

    /// The download's size, once known.
    pub fn total(&self, total: u64) {
        if let Ok(mut q) = self.shared.lock() {
            if let Some(i) = q.by_seq(self.seq) {
                i.total = total;
            }
        }
    }
}

/// What the worker hands each item to.
pub trait Runner<P> {
    /// Does the work for one item: `Ok(note)` when it ended well. `stop` ends
    /// it early, until the setup has started.
    fn run(
        &self,
        item: &P,
        op: Op,
        progress: &AtomicU64,
        stop: &AtomicBool,
        report: &Reporter<'_, P>,
    ) -> Result<String, String>;
}

/// The worker: takes waiting items in order, one at a time, until none is
/// left. Call it on a thread after [`Queue::claim_worker`] returned true;
/// `changed` is called after every change of state (to repaint).
pub fn work<P: Clone>(shared: &Shared<P>, runner: &dyn Runner<P>, changed: &dyn Fn()) {
    loop {
        let next = {
            let Ok(mut q) = shared.lock() else { return };
            match q.items.iter().position(|i| i.stage == Stage::Waiting) {
                Some(index) if !q.stop.load(Ordering::Relaxed) => {
                    let item = &mut q.items[index];
                    item.stage = Stage::Downloading;
                    let job = (
                        item.seq,
                        item.payload.clone(),
                        item.op,
                        item.progress.clone(),
                        item.cancel.clone(),
                    );
                    Some(job)
                }
                _ => {
                    q.worker = false;
                    None
                }
            }
        };
        changed();
        let Some((seq, payload, op, progress, stop)) = next else {
            return;
        };
        let report = Reporter { shared, seq };
        let result = runner.run(&payload, op, &progress, &stop, &report);
        if let Ok(mut q) = shared.lock() {
            if let Some(i) = q.by_seq(seq) {
                let stopped = stop.load(Ordering::Relaxed) && i.stage != Stage::Installing;
                i.stage = match result {
                    Ok(note) => Stage::Done(note),
                    Err(_) if stopped => Stage::Cancelled,
                    Err(why) => Stage::Failed(why),
                };
            }
        }
        changed();
    }
}

// ---------------------------------------------------------------------------
// Which apps can be ticked
// ---------------------------------------------------------------------------

/// What a ticked app would get, from its state: an install when it is not
/// installed and a download is known, an update when one is available,
/// nothing otherwise (installed and current, coming soon, nothing to
/// download, or already queued).
pub fn selectable(installed: bool, update: bool, downloadable: bool, queued: bool) -> Option<Op> {
    if queued || !downloadable {
        return None;
    }
    match (installed, update) {
        (false, _) => Some(Op::Install),
        (true, true) => Some(Op::Update),
        (true, false) => None,
    }
}

/// The words of the selection bar's note, from how many of the ticked
/// installs are Forge apps (installed with their default options) and which
/// other apps have no quiet install (their own setup opens).
pub fn bar_note(forge_installs: usize, own_window: &[String]) -> String {
    let mut parts = Vec::new();
    if forge_installs > 0 {
        parts.push("Forge apps install quietly with their default options".to_string());
    }
    match own_window.len() {
        0 => {}
        1 => parts.push(format!("{} will show its own setup", own_window[0])),
        _ => parts.push(format!(
            "{} will show their own setup",
            join_names(own_window)
        )),
    }
    if parts.is_empty() {
        "One at a time, quietly".into()
    } else {
        format!("One at a time. {}.", parts.join("; "))
    }
}

/// `A`, `A and B`, `A, B and C`.
pub fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_rules() {
        assert_eq!(selectable(false, false, true, false), Some(Op::Install));
        assert_eq!(selectable(true, true, true, false), Some(Op::Update));
        // Installed and current: nothing to do.
        assert_eq!(selectable(true, false, true, false), None);
        // No download known (coming soon, winget only): cannot be ticked.
        assert_eq!(selectable(false, false, false, false), None);
        // Already in the queue.
        assert_eq!(selectable(false, false, true, true), None);
    }

    #[test]
    fn bar_notes() {
        assert_eq!(bar_note(0, &[]), "One at a time, quietly");
        assert!(bar_note(2, &[]).contains("default options"));
        let n = bar_note(1, &["MPC-HC".into(), "Mister Download Manager".into()]);
        assert!(
            n.contains("MPC-HC and Mister Download Manager will show their own setup"),
            "{n}"
        );
        assert!(bar_note(0, &["X".into()]).contains("X will show its own setup"));
        assert_eq!(
            join_names(&["A".into(), "B".into(), "C".into()]),
            "A, B and C"
        );
    }

    #[test]
    fn no_duplicates_and_cancel_only_waiting() {
        let mut q: Queue<()> = Queue::default();
        assert!(q.add(Scope::Forge, "a", "A", Op::Install, false, ()));
        assert!(!q.add(Scope::Forge, "a", "A", Op::Install, false, ()));
        // Same id in the other scope is another app.
        assert!(q.add(Scope::Other, "a", "A", Op::Install, false, ()));
        q.items[0].stage = Stage::Installing;
        assert!(
            !q.cancel(Scope::Forge, "a"),
            "a running item is not cancelled"
        );
        assert!(q.cancel(Scope::Other, "a"));
        assert_eq!(q.summary().cancelled, 1);
        assert!(q.busy());
        // Trying an ended app again replaces its earlier result.
        assert!(q.add(Scope::Other, "a", "A", Op::Install, false, ()));
        assert_eq!(q.items.len(), 2);
        assert!(q.cancel(Scope::Other, "a"));
        q.items[0].stage = Stage::Done(String::new());
        assert!(q.finished());
        q.clear_finished();
        assert!(q.items.is_empty());
    }
}
