pub const SAMPLES: usize = 9;
pub const START: u32 = 200 * 16;
pub const END: u32 = 400 * 16;

#[derive(Clone, Copy)]
pub struct Reading {
    time_ms: u64,
    active: bool,
}

impl Reading {
    pub fn new(time_ms: u64, active: bool) -> Self {
        Self { time_ms, active }
    }

    pub fn at(self, now: u64) -> Option<bool> {
        // A single scan must expire before it can satisfy the 30 ms presence check.
        (now - self.time_ms < 30).then_some(self.active)
    }
}

// Record every transition in the sampling task, including invalid scans.
// A caller seeing only the latest state must not miss a release and re-press.
#[derive(Clone, Copy)]
pub struct History {
    reading: Option<Reading>,
    changes: u32,
}

impl History {
    pub const EMPTY: Self = Self {
        reading: None,
        changes: 0,
    };

    pub fn push(&mut self, now: u64, active: Option<bool>) {
        if let Some(prev) = self.reading {
            if prev.at(now).is_none() {
                self.changes = self.changes.wrapping_add(2);
            } else if Some(prev.active) != active {
                self.changes = self.changes.wrapping_add(1);
            }
        } else if active.is_some() {
            self.changes = self.changes.wrapping_add(1);
        }
        self.reading = active.map(|v| Reading::new(now, v));
    }

    pub fn read(self, now: u64, seen: &core::cell::Cell<u32>) -> Option<bool> {
        if self.changes.wrapping_sub(seen.replace(self.changes)) > 1 {
            return None;
        }
        self.reading?.at(now)
    }
}

#[derive(Default)]
pub struct Filter {
    base: i32,
    touched: bool,
    lower: [i32; 5],
    count: usize,
}

impl Filter {
    pub fn settling(&self) -> bool {
        self.count != 0
    }

    pub fn update(&mut self, ticks: [u32; SAMPLES]) -> Option<bool> {
        let mut samples = [0i32; SAMPLES];
        let mut n = 0;
        for tick in ticks {
            if (START..END).contains(&tick) {
                samples[n] = (tick - START) as i32;
                n += 1;
            }
        }
        if n < 5 {
            self.count = 0;
            return None;
        }
        samples[..n].sort_unstable();
        let raw = samples[n / 2];

        // Q8 baseline tracks slow drift only while idle. Hysteresis stabilizes long holds.
        if self.base == 0 {
            self.base = raw * 256;
        }
        let idle = self.base / 256;
        let threshold = (idle / 8).max(12);
        // Power-up under a finger can seed a high baseline. Require a stable
        // lower plateau before recalibrating, then start a fresh release guard.
        if idle - raw >= threshold / 2 {
            self.touched = false;
            if self.lower[..self.count]
                .iter()
                .any(|v| (raw - v).abs() > (raw / 16).max(6))
            {
                self.count = 0;
            }
            self.lower[self.count] = raw;
            self.count += 1;
            if self.count < self.lower.len() {
                return None;
            }
            self.lower.sort_unstable();
            self.base = self.lower[self.lower.len() / 2] * 256;
            self.count = 0;
            return Some(false);
        }
        self.count = 0;
        self.touched = raw - idle
            >= if self.touched {
                threshold / 2
            } else {
                threshold
            };
        if !self.touched {
            let error = raw * 256 - self.base;
            self.base += error / if error < 0 { 8 } else { 64 };
        }
        Some(self.touched)
    }
}
