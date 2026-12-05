use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(450);
const MAX_DELAY: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Autosave {
    first: Option<Instant>,
    due: Option<Instant>,
    retrying: bool,
}

impl Autosave {
    pub fn changed(&mut self, now: Instant) {
        if self.retrying {
            return;
        }
        let first = *self.first.get_or_insert(now);
        self.due = Some((now + QUIET).min(first + MAX_DELAY));
    }

    pub fn pending(&self) -> bool {
        self.due.is_some()
    }

    pub fn ready(&self, now: Instant) -> bool {
        self.due.is_some_and(|due| due <= now)
    }

    pub fn retry(&mut self, now: Instant) {
        self.retrying = true;
        self.due = Some(now + MAX_DELAY);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequent_changes_still_save_and_failures_back_off() {
        let start = Instant::now();
        let mut draft = Autosave::default();
        for elapsed in (0..2000).step_by(100) {
            let now = start + Duration::from_millis(elapsed);
            draft.changed(now);
            assert!(!draft.ready(now));
        }
        let checkpoint = start + MAX_DELAY;
        draft.changed(checkpoint);
        assert!(draft.ready(checkpoint));
        draft.retry(checkpoint);
        draft.changed(checkpoint + Duration::from_millis(20));
        assert!(!draft.ready(checkpoint + Duration::from_millis(500)));
        assert!(draft.ready(checkpoint + MAX_DELAY));
        draft.clear();
        assert!(!draft.pending());
    }
}
