//! Bounded RPC ownership, cooperative cancellation, and allocation receipts.
use crate::gfn::ServiceError;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const MAX_ACTIVE: usize = 8;
const MAX_BACKGROUND: usize = 4;
const MAX_ARTWORK: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RequestClass {
    Control,
    Background,
    Artwork,
}

impl RequestClass {
    fn for_method(method: &str) -> Self {
        if method == "artwork.resolve" {
            Self::Artwork
        } else if method.starts_with("catalog.")
            || method == "network.regions.ping"
            || method == "queue.servers.list"
        {
            Self::Background
        } else {
            Self::Control
        }
    }
}

#[derive(Default)]
struct RequestState {
    receipt: Mutex<Receipt>,
    wake: Condvar,
}

#[derive(Default)]
struct Receipt {
    cancellation: CancellationState,
    accepted: bool,
}

#[derive(Default, PartialEq, Eq)]
enum CancellationState {
    #[default]
    Active,
    CommitEntered,
    Cancelled,
}

impl CancellationState {
    fn check(&self) -> Result<(), ServiceError> {
        if *self == Self::Cancelled {
            Err(ServiceError {
                code: "cancelled",
                message: "Request cancelled".into(),
            })
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Default)]
pub struct Cancellation(Arc<RequestState>);
impl Cancellation {
    pub fn commit<T>(
        &self,
        work: impl FnOnce() -> Result<T, ServiceError>,
    ) -> Result<T, ServiceError> {
        {
            let mut receipt = self.0.receipt.lock().expect("request receipt poisoned");
            receipt.cancellation.check()?;
            receipt.cancellation = CancellationState::CommitEntered;
        }
        work()
    }
    pub fn cancelled(&self) -> bool {
        self.0
            .receipt
            .lock()
            .expect("request receipt poisoned")
            .cancellation
            == CancellationState::Cancelled
    }

    pub fn await_acceptance(&self, timeout: Duration) -> bool {
        let receipt = self.0.receipt.lock().expect("request receipt poisoned");
        let (receipt, _) = self
            .0
            .wake
            .wait_timeout_while(receipt, timeout, |receipt| {
                !receipt.accepted && receipt.cancellation != CancellationState::Cancelled
            })
            .expect("request receipt poisoned");
        receipt.accepted && receipt.cancellation != CancellationState::Cancelled
    }

    /// Waits for `duration`, returning early with `cancelled` if the request is cancelled.
    /// Must not be called from inside `commit`, which holds the same lock.
    pub fn sleep(&self, duration: Duration) -> Result<(), ServiceError> {
        let receipt = self.0.receipt.lock().expect("request receipt poisoned");
        drop(
            self.0
                .wake
                .wait_timeout_while(receipt, duration, |receipt| {
                    receipt.cancellation != CancellationState::Cancelled
                })
                .expect("request receipt poisoned"),
        );
        self.check()
    }

    pub fn check(&self) -> Result<(), ServiceError> {
        self.0
            .receipt
            .lock()
            .expect("request receipt poisoned")
            .cancellation
            .check()
    }
}

#[derive(Default)]
pub struct Requests(Mutex<HashMap<String, (RequestClass, Cancellation)>>);
impl Requests {
    pub fn admit(self: &Arc<Self>, id: &str, method: &str) -> Option<Permit> {
        let class = RequestClass::for_method(method);
        let mut active = self.0.lock().expect("request state poisoned");
        if active.contains_key(id) {
            return None;
        }
        // These lookups consult the disk index and queue misses onto a
        // separate download pool. They can finish while provider RPCs wait on
        // the network, without consuming reserved session or catalog capacity.
        let artwork = active
            .values()
            .filter(|(class, _)| *class == RequestClass::Artwork)
            .count();
        let at_capacity = match class {
            RequestClass::Artwork => artwork >= MAX_ARTWORK,
            RequestClass::Control => active.len() - artwork >= MAX_ACTIVE,
            RequestClass::Background => {
                active.len() - artwork >= MAX_ACTIVE
                    || active
                        .values()
                        .filter(|(class, _)| *class == RequestClass::Background)
                        .count()
                        >= MAX_BACKGROUND
            }
        };
        if at_capacity {
            return None;
        }
        let token = Cancellation::default();
        active.insert(id.into(), (class, token.clone()));
        Some(Permit {
            owner: self.clone(),
            id: id.into(),
            token,
        })
    }
    pub fn cancel(&self, id: &str) {
        let token = self
            .0
            .lock()
            .expect("request state poisoned")
            .get(id)
            .map(|(_, token)| token.clone());
        if let Some(token) = token {
            token
                .0
                .receipt
                .lock()
                .expect("request receipt poisoned")
                .cancellation = CancellationState::Cancelled;
            token.0.wake.notify_all();
        }
    }

    pub fn acknowledge(&self, id: &str) {
        let token = self
            .0
            .lock()
            .expect("request state poisoned")
            .get(id)
            .map(|(_, token)| token.clone());
        if let Some(token) = token {
            token
                .0
                .receipt
                .lock()
                .expect("request receipt poisoned")
                .accepted = true;
            token.0.wake.notify_all();
        }
    }
}

pub struct Permit {
    owner: Arc<Requests>,
    id: String,
    pub token: Cancellation,
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.owner
            .0
            .lock()
            .expect("request state poisoned")
            .remove(&self.id);
    }
}

thread_local! { static CURRENT: RefCell<Cancellation> = RefCell::default(); }
pub fn current() -> Cancellation {
    CURRENT.with(|token| token.borrow().clone())
}
pub fn check() -> Result<(), ServiceError> {
    current().check()
}

// A request worker is synchronous. Scoped child threads explicitly clone the
// token; cache/download workers intentionally have independent lifetimes.
pub fn scope<T>(token: Cancellation, work: impl FnOnce() -> T) -> T {
    struct Restore(Cancellation);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.with(|token| *token.borrow_mut() = self.0.clone());
        }
    }
    let _restore = Restore(CURRENT.with(|current| current.replace(token)));
    work()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocked_commit_does_not_block_cancellation_or_unrelated_control_traffic() {
        let requests = Arc::new(Requests::default());
        let login = requests.admit("login", "auth.device.complete").unwrap();
        let allocation = requests.admit("allocation", "session.create").unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (progress_tx, progress_rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let token = login.token.clone();
            let worker = scope.spawn(move || {
                token.commit(|| {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                    Ok("committed")
                })
            });
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let reader = scope.spawn(|| {
                requests.cancel("login");
                requests.acknowledge("allocation");
                let unrelated = requests.admit("status", "app.status").unwrap();
                drop(unrelated);
                progress_tx.send(()).unwrap();
            });
            let progress = progress_rx.recv_timeout(Duration::from_millis(500));
            release_tx.send(()).unwrap();
            assert_eq!(worker.join().unwrap().unwrap(), "committed");
            reader.join().unwrap();
            assert!(
                progress.is_ok(),
                "control reader blocked behind credential commit"
            );
            assert!(login.token.cancelled());
            assert!(allocation.token.await_acceptance(Duration::ZERO));
        });
    }
    #[test]
    fn auth_commit_fence_rejects_prior_cancellation_and_finishes_entered_commit() {
        let requests = Arc::new(Requests::default());
        let permit = requests.admit("login", "auth.device.complete").unwrap();
        requests.cancel("login");
        assert!(
            permit
                .token
                .commit(|| -> Result<(), ServiceError> { panic!("cancelled commit ran") })
                .is_err()
        );
        let permit = requests.admit("second", "auth.device.complete").unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let token = permit.token.clone();
        std::thread::scope(|scope| {
            let worker = scope.spawn(move || {
                token.commit(|| {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                    Ok("committed")
                })
            });
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let cancellation = scope.spawn(|| requests.cancel("second"));
            release_tx.send(()).unwrap();
            assert_eq!(worker.join().unwrap().unwrap(), "committed");
            cancellation.join().unwrap();
        });
        assert!(permit.token.cancelled());
    }
    #[test]
    fn allocation_receipt_requires_acceptance_and_cancellation_wins() {
        let requests = Arc::new(Requests::default());
        let permit = requests.admit("create", "session.create").unwrap();
        assert!(!permit.token.await_acceptance(Duration::ZERO));
        requests.acknowledge("unknown");
        assert!(!permit.token.await_acceptance(Duration::ZERO));
        requests.acknowledge("create");
        assert!(permit.token.await_acceptance(Duration::ZERO));
        requests.cancel("create");
        assert!(!permit.token.await_acceptance(Duration::ZERO));
    }

    #[test]
    fn cancellation_wakes_pending_allocation_receipt() {
        let requests = Arc::new(Requests::default());
        let permit = requests.admit("create", "session.create").unwrap();
        std::thread::scope(|scope| {
            let token = permit.token.clone();
            let worker = scope.spawn(move || token.await_acceptance(Duration::from_secs(10)));
            requests.cancel("create");
            assert!(!worker.join().unwrap());
        });
    }
    #[test]
    fn cancellation_interrupts_a_request_sleep() {
        let started = std::time::Instant::now();
        assert!(
            Cancellation::default()
                .sleep(Duration::from_millis(20))
                .is_ok()
        );
        assert!(started.elapsed() >= Duration::from_millis(20));

        let requests = Arc::new(Requests::default());
        let permit = requests.admit("discovery", "session.remote.list").unwrap();
        let started = std::time::Instant::now();
        std::thread::scope(|scope| {
            let token = permit.token.clone();
            let worker = scope.spawn(move || token.sleep(Duration::from_secs(10)));
            std::thread::sleep(Duration::from_millis(50));
            requests.cancel("discovery");
            assert_eq!(worker.join().unwrap().unwrap_err().code, "cancelled");
        });
        assert!(started.elapsed() < Duration::from_secs(5));
    }
    #[test]
    fn background_load_reserves_control_capacity_until_workers_really_exit() {
        let requests = Arc::new(Requests::default());
        let mut permits = Vec::new();
        for id in 0..4 {
            permits.push(
                requests
                    .admit(&id.to_string(), "catalog.store.local")
                    .unwrap(),
            );
        }
        requests.cancel("0");
        assert!(permits[0].token.cancelled());
        assert!(requests.admit("more", "catalog.store.local").is_none());
        for id in 4..8 {
            permits.push(requests.admit(&id.to_string(), "session.poll").unwrap());
        }
        assert!(requests.admit("overflow", "session.stop").is_none());
        permits.clear();
        assert!(requests.admit("new", "catalog.store.local").is_some());
    }

    #[test]
    fn artwork_resolves_while_catalog_and_control_are_at_capacity() {
        let requests = Arc::new(Requests::default());
        let mut artwork = Vec::new();
        for id in 0..MAX_ARTWORK {
            artwork.push(
                requests
                    .admit(&format!("artwork-{id}"), "artwork.resolve")
                    .unwrap(),
            );
        }
        assert!(requests.admit("extra-artwork", "artwork.resolve").is_none());

        let mut requests_in_flight = Vec::new();
        for id in 0..MAX_ACTIVE {
            let method = if id < MAX_BACKGROUND {
                "catalog.store.local"
            } else {
                "session.poll"
            };
            requests_in_flight.push(requests.admit(&id.to_string(), method).unwrap());
        }
        assert!(
            requests
                .admit("extra-catalog", "catalog.store.local")
                .is_none()
        );
        assert!(requests.admit("extra-control", "session.poll").is_none());
        artwork.pop();
        assert!(requests.admit("next-cover", "artwork.resolve").is_some());
    }

    #[test]
    fn unknown_cancels_do_not_accumulate_and_scopes_restore() {
        let requests = Arc::new(Requests::default());
        for id in 0..10000 {
            requests.cancel(&id.to_string());
        }
        assert!(requests.0.lock().unwrap().is_empty());
        let permit = requests.admit("work", "catalog.store.local").unwrap();
        assert!(requests.admit("work", "session.poll").is_none());
        requests.cancel("work");
        scope(permit.token.clone(), || {
            assert_eq!(check().unwrap_err().code, "cancelled")
        });
        assert!(check().is_ok());
    }
}
