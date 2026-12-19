use std::{
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst},
    time::{Duration, Instant},
};

// A single atomic snapshot prevents spurious timeout during resume: a running
// token is an absolute offset from epoch, a paused token is the *remaining* time.
const PAUSED: u64 = 1 << 63;
const EXPIRED: u64 = PAUSED - 1;

pub(crate) struct DeadlineState {
    pub epoch: Instant,
    token: AtomicU64,
    pub aborted: AtomicBool,
    pub reason: std::sync::OnceLock<String>,
    wants_pause: AtomicBool,
    parked: AtomicBool,
    pub outstanding: AtomicUsize,
}

impl DeadlineState {
    pub fn new(ms: u64) -> Self {
        Self {
            epoch: Instant::now(),
            token: AtomicU64::new(ms.saturating_mul(1_000_000).min(EXPIRED - 1)),
            aborted: AtomicBool::new(false),
            reason: std::sync::OnceLock::new(),
            wants_pause: AtomicBool::new(false),
            parked: AtomicBool::new(false),
            outstanding: AtomicUsize::new(0),
        }
    }

    fn now(&self) -> u64 {
        self.epoch.elapsed().as_nanos().min(u128::from(EXPIRED - 1)) as u64
    }

    pub fn timed_out(&self) -> bool {
        loop {
            let t = self.token.load(SeqCst);
            if t == EXPIRED {
                return true;
            }
            if t & PAUSED != 0 || self.now() < t {
                return false;
            }
            if self
                .token
                .compare_exchange(t, EXPIRED, SeqCst, SeqCst)
                .is_ok()
            {
                return true;
            }
        }
    }

    pub fn stopped(&self) -> bool {
        self.aborted.load(SeqCst) || self.timed_out()
    }

    // Called by the sole IPC reader. Never resurrect an expired execution.
    pub fn pause(&self) {
        if self.outstanding.load(SeqCst) == 0 {
            return;
        }
        self.wants_pause.store(true, SeqCst);
        self.maybe_pause();
    }

    pub fn park(&self) {
        self.parked.store(true, SeqCst);
        self.maybe_pause();
    }

    pub fn unpark(&self) {
        self.parked.store(false, SeqCst);
        self.resume_clock();
    }

    fn maybe_pause(&self) {
        if !self.wants_pause.load(SeqCst) || !self.parked.load(SeqCst) {
            return;
        }
        let t = self.token.load(SeqCst);
        let now = self.now();
        if t < EXPIRED && now < t {
            let _ = self
                .token
                .compare_exchange(t, PAUSED | (t - now), SeqCst, SeqCst);
        }
        if !self.wants_pause.load(SeqCst) || !self.parked.load(SeqCst) {
            self.resume_clock();
        }
    }

    pub fn resume(&self) {
        self.wants_pause.store(false, SeqCst);
        self.resume_clock();
    }

    fn resume_clock(&self) {
        let t = self.token.load(SeqCst);
        if t & PAUSED != 0 {
            let end = self.now().saturating_add(t & !PAUSED).min(EXPIRED - 1);
            let _ = self.token.compare_exchange(t, end, SeqCst, SeqCst);
        }
    }

    pub fn wait_time(&self) -> Option<Duration> {
        let t = self.token.load(SeqCst);
        if t & PAUSED != 0 {
            None
        } else {
            Some(Duration::from_nanos(if t == EXPIRED {
                0
            } else {
                t.saturating_sub(self.now())
            }))
        }
    }
}
