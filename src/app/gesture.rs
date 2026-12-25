// One authorization per fresh press. Release must be stable; interruption resets hold time.
#[derive(Default)]
pub struct Gesture {
    last: Option<u64>,
    released: Option<u64>,
    armed: bool,
    held: Option<u64>,
    done: bool,
}

impl Gesture {
    pub fn sample(&mut self, now: u64, pressed: Option<bool>, hold: u64) -> bool {
        if self.done {
            return false;
        }
        let Some(pressed) = pressed else {
            *self = Self::default();
            return false;
        };
        if self.last.is_some_and(|last| now < last || now - last > 30) {
            *self = Self::default();
        }
        self.last = Some(now);
        if !pressed {
            if self.held.take().is_some() {
                self.armed = false
            }
            if now - *self.released.get_or_insert(now) >= 30 {
                self.armed = true
            }
        } else {
            self.released = None;
            if self.armed && now - *self.held.get_or_insert(now) >= hold {
                self.done = true;
                return true;
            }
        }
        false
    }
}

// Keep the phase across OpenSK keepalive windows, starting visibly on.
fn prompt_color(color: u32, elapsed_ms: u64) -> u32 {
    if elapsed_ms % 700 < 450 { color } else { 0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdatePhase {
    Release,
    Ready,
    Holding,
    Approved,
}

impl UpdatePhase {
    fn purple_on(self, elapsed_ms: u64, pressed: Option<bool>) -> bool {
        match self {
            Self::Release => pressed == Some(true) && elapsed_ms % 160 < 80,
            Self::Ready => elapsed_ms % 500 < 300,
            Self::Holding => true,
            Self::Approved => false,
        }
    }
}

impl Gesture {
    // Do not invite a press until the fresh-release guard is armed.
    fn update_phase(&mut self, now: u64, pressed: Option<bool>) -> UpdatePhase {
        if self.sample(now, pressed, 5000) {
            UpdatePhase::Approved
        } else if self.done || !self.armed {
            UpdatePhase::Release
        } else if self.held.is_some() {
            UpdatePhase::Holding
        } else {
            UpdatePhase::Ready
        }
    }
}
