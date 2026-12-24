use std::collections::VecDeque;
use std::sync::mpsc::SyncSender;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuePush {
    Added,
    DroppedOldest,
    Full,
    Closed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum QueuePop<T> {
    Item(T),
    TimedOut,
    Closed,
}

#[derive(Debug)]
struct State<T> {
    items: VecDeque<T>,
    closed: bool,
}

#[derive(Debug)]
pub struct BoundedQueue<T> {
    capacity: usize,
    state: Mutex<State<T>>,
    ready: Condvar,
    output_notification: Option<SyncSender<()>>,
}

impl<T> BoundedQueue<T> {
    pub fn new(capacity: usize) -> Self {
        Self::with_output_notification(capacity, None)
    }

    pub fn with_output_notification(
        capacity: usize,
        output_notification: Option<SyncSender<()>>,
    ) -> Self {
        assert!(capacity > 0, "queue capacity must be non-zero");
        Self {
            capacity,
            state: Mutex::new(State {
                items: VecDeque::with_capacity(capacity),
                closed: false,
            }),
            ready: Condvar::new(),
            output_notification,
        }
    }

    pub fn notify_output(&self) {
        if let Some(notification) = &self.output_notification {
            let _ = notification.try_send(());
        }
    }

    fn notify_new_item(&self, len: usize) {
        self.ready.notify_one();
        if len == 1 {
            self.notify_output();
        }
    }

    pub fn push_latest(&self, item: T) -> QueuePush {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if state.closed {
            return QueuePush::Closed;
        }
        let outcome = if state.items.len() == self.capacity {
            state.items.pop_front();
            QueuePush::DroppedOldest
        } else {
            QueuePush::Added
        };
        state.items.push_back(item);
        self.notify_new_item(state.items.len());
        outcome
    }

    pub fn push(&self, item: T) -> QueuePush {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if state.closed {
            return QueuePush::Closed;
        }
        if state.items.len() == self.capacity {
            return QueuePush::Full;
        }
        state.items.push_back(item);
        self.notify_new_item(state.items.len());
        QueuePush::Added
    }

    pub fn replace(&self, item: T) -> QueuePush {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if state.closed {
            return QueuePush::Closed;
        }
        let outcome = if state.items.is_empty() {
            QueuePush::Added
        } else {
            QueuePush::DroppedOldest
        };
        state.items.clear();
        state.items.push_back(item);
        self.notify_new_item(state.items.len());
        outcome
    }

    pub fn replace_where(&self, item: T, mut should_remove: impl FnMut(&T) -> bool) -> QueuePush {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if state.closed {
            return QueuePush::Closed;
        }
        let original_len = state.items.len();
        state.items.retain(|queued| !should_remove(queued));
        if state.items.len() == self.capacity {
            return QueuePush::Full;
        }
        let outcome = if state.items.len() == original_len {
            QueuePush::Added
        } else {
            QueuePush::DroppedOldest
        };
        state.items.push_back(item);
        self.notify_new_item(state.items.len());
        outcome
    }

    /// Remove every queued item matching `should_remove`; returns how many.
    pub fn remove_where(&self, mut should_remove: impl FnMut(&T) -> bool) -> usize {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let original_len = state.items.len();
        state.items.retain(|queued| !should_remove(queued));
        original_len - state.items.len()
    }

    pub fn try_pop(&self) -> Option<T> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .items
            .pop_front()
    }

    pub fn try_pop_latest(&self) -> Option<(T, usize)> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let latest = state.items.pop_back()?;
        let skipped = state.items.len();
        state.items.clear();
        Some((latest, skipped))
    }

    pub fn wait_pop(&self, timeout: Duration) -> QueuePop<T> {
        let start = Instant::now();
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        loop {
            if let Some(item) = state.items.pop_front() {
                return QueuePop::Item(item);
            }
            if state.closed {
                return QueuePop::Closed;
            }
            let Some(remaining) = timeout.checked_sub(start.elapsed()) else {
                return QueuePop::TimedOut;
            };
            let (next, result) = self
                .ready
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poison| poison.into_inner());
            state = next;
            if result.timed_out() {
                return state
                    .items
                    .pop_front()
                    .map_or(QueuePop::TimedOut, QueuePop::Item);
            }
        }
    }

    pub fn pop_timeout(&self, timeout: Duration) -> Option<T> {
        match self.wait_pop(timeout) {
            QueuePop::Item(item) => Some(item),
            QueuePop::TimedOut | QueuePop::Closed => None,
        }
    }

    pub fn clear(&self) {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .items
            .clear();
    }

    pub fn is_closed(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .closed
    }

    pub fn wait_for_close(&self, timeout: Duration) -> bool {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let (state, _) = self
            .ready
            .wait_timeout_while(state, timeout, |state| !state.closed)
            .unwrap_or_else(|poison| poison.into_inner());
        state.closed
    }

    pub fn close(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        state.closed = true;
        state.items.clear();
        self.ready.notify_all();
        self.notify_output();
    }

    pub fn len(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .items
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_notifications_coalesce_across_queues_and_rearm_after_drain() {
        use std::sync::mpsc::{TryRecvError, sync_channel};

        let (ready, output) = sync_channel(1);
        let frames = BoundedQueue::with_output_notification(3, Some(ready.clone()));
        let events = BoundedQueue::with_output_notification(3, Some(ready));
        assert_eq!(output.try_recv(), Err(TryRecvError::Empty));

        frames.push_latest(1);
        frames.push_latest(2);
        events.push_latest(3);
        assert_eq!(output.try_recv(), Ok(()));
        assert_eq!(frames.try_pop_latest(), Some((2, 1)));
        assert_eq!(events.try_pop(), Some(3));
        assert_eq!(output.try_recv(), Err(TryRecvError::Empty));

        events.push_latest(4);
        assert_eq!(output.try_recv(), Ok(()));
        assert_eq!(events.try_pop(), Some(4));
        frames.notify_output();
        assert_eq!(output.try_recv(), Ok(()));
        assert_eq!(output.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn remove_where_keeps_the_other_items_in_order() {
        let queue = BoundedQueue::new(4);
        for value in [1, 2, 3, 4] {
            assert_eq!(queue.push(value), QueuePush::Added);
        }
        assert_eq!(queue.remove_where(|value| value % 2 == 0), 2);
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.try_pop(), Some(1));
        assert_eq!(queue.try_pop(), Some(3));
    }

    #[test]
    fn latest_pop_discards_stale_frames_and_counts_them() {
        let queue = BoundedQueue::new(3);
        assert_eq!(queue.try_pop_latest(), None);
        for frame in 1..=3 {
            assert_eq!(queue.push(frame), QueuePush::Added);
        }
        assert_eq!(queue.try_pop_latest(), Some((3, 2)));
        assert_eq!(queue.try_pop_latest(), None);
        assert_eq!(queue.push(4), QueuePush::Added);
        assert_eq!(queue.try_pop_latest(), Some((4, 0)));
    }

    #[test]
    fn keeps_newest_items_at_capacity() {
        let queue = BoundedQueue::new(2);
        assert_eq!(queue.push_latest(1), QueuePush::Added);
        assert_eq!(queue.push_latest(2), QueuePush::Added);
        assert_eq!(queue.push_latest(3), QueuePush::DroppedOldest);
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.try_pop(), Some(2));
        assert_eq!(queue.try_pop(), Some(3));
    }

    #[test]
    fn close_wakes_waiters_and_rejects_pushes() {
        let queue = BoundedQueue::new(1);
        queue.close();
        assert_eq!(queue.wait_pop(Duration::from_secs(1)), QueuePop::Closed);
        assert_eq!(queue.push_latest(1), QueuePush::Closed);
        assert_eq!(queue.push(1), QueuePush::Closed);
    }

    #[test]
    fn timeout_does_not_close_an_idle_queue() {
        let queue = BoundedQueue::new(1);
        assert_eq!(queue.wait_pop(Duration::from_millis(1)), QueuePop::TimedOut);
        assert_eq!(queue.push_latest(7), QueuePush::Added);
        assert_eq!(queue.wait_pop(Duration::from_secs(1)), QueuePop::Item(7));
    }

    #[test]
    fn non_evicting_push_and_atomic_replace_preserve_control() {
        let queue = BoundedQueue::new(1);
        assert_eq!(queue.push(1), QueuePush::Added);
        assert_eq!(queue.push(2), QueuePush::Full);
        assert_eq!(queue.replace(3), QueuePush::DroppedOldest);
        assert_eq!(queue.try_pop(), Some(3));
    }

    #[test]
    fn conditional_replace_never_removes_control() {
        let queue = BoundedQueue::new(2);
        assert_eq!(queue.push((false, 1)), QueuePush::Added);
        assert_eq!(queue.push((true, 2)), QueuePush::Added);
        assert_eq!(
            queue.replace_where((true, 3), |(media, _)| *media),
            QueuePush::DroppedOldest
        );
        assert_eq!(queue.try_pop(), Some((false, 1)));
        assert_eq!(queue.try_pop(), Some((true, 3)));
    }
}
