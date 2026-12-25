mod store;

use crate::{board::*, flash::*};
use alloc::{vec, vec::Vec};
use embassy_futures::block_on;
use embassy_nrf::{mode::Blocking, rng::Rng};
use embassy_time::{Duration, Instant, with_timeout};
use opensk::{
    Ctap, Transport,
    api::{clock::Clock, connection::*, customization::*, key_store, user_presence::*},
    ctap::{Channel, status_code::*},
    env::Env,
};
use store::Store;

include!("gesture.rs");

const RUNNING: usize = if cfg!(feature = "slot-b") {
    SLOT_B
} else {
    SLOT_A
};

#[cortex_m_rt::entry]
fn main() -> ! {
    crate::heap();
    assert_eq!(rd(RUNNING + SELECTOR) as usize, RUNNING);
    let trial = rd(GP) == TRIAL;
    wr(GP, NORMAL);
    let p = init_app();
    let mut dog = p.watchdog;

    let Some(touch) = p.touch else {
        if trial {
            reboot(NORMAL)
        }
        loop {
            dog.pet();
            blink(RED, 500);
            embassy_time::block_for(Duration::from_millis(50));
        }
    };

    led(8);
    let reason = rd(REASON);
    wr(REASON, reason);
    if reason != 4 {
        clear_receipt();
    }
    let mut rng = Rng::new_blocking(p.rng);
    rng.set_bias_correction(true);

    // Clear each mailbox word as the derived key is read.
    let mut key = zeroize::Zeroizing::new([0u8; 32]);
    take_mail(&mut key);

    let mut prefix = [0u8; 16];
    rng.blocking_fill_bytes(&mut prefix);
    let Ok(store) = Store::open(key, prefix, trial) else {
        if trial {
            reboot(NORMAL);
        }
        // Never expose a stale credential set or reset-loop on media errors.
        loop {
            dog.pet();
            pulse(RED, 100);
            embassy_time::block_for(Duration::from_millis(100));
            pulse(RED, 100);
            embassy_time::block_for(Duration::from_millis(700));
        }
    };

    let (fido, mut management) = usb(p.usbd);
    let mut ctap = Ctap::new(Device {
        hid: ctap_tx::start(fido),
        processing: None,
        rng,
        touch,
        gesture: Gesture::default(),
        prompt_start: 0,
        color: YELLOW,
        store,
        reset: NORMAL,
        lock_warning_until: None,
        soft: reason != 0,
    });

    // Confirm a successful trial by resetting before serving any host requests.
    if trial {
        use sha2::{Digest, Sha384};
        assert_eq!(
            Sha384::digest(b"abc")[..8],
            [0xcb, 0x00, 0x75, 0x3f, 0x45, 0xa3, 0x5e, 0x8b]
        );
        let a = ctap.env().rng.blocking_next_u64();
        assert_ne!(a, ctap.env().rng.blocking_next_u64());
        // A trial without a functioning sensor would leave no way to authorize the next update.
        let deadline = Instant::now() + Duration::from_secs(1);
        while ctap.env().touch.read().is_none() {
            if Instant::now() >= deadline {
                reboot(NORMAL);
            }
            embassy_time::block_for(Duration::from_millis(5));
        }
        reboot(CONFIRM)
    }

    pulse(GREEN, 180);
    let mut buf = [0; 64];
    loop {
        dog.pet();
        use embassy_futures::select::{Either, select};
        let mut request = [0; 64];
        let input = block_on(with_timeout(
            Duration::from_millis(250),
            select(management.read(&mut request), ctap.env().hid.read(&mut buf)),
        ));
        if let Ok(Either::First(Ok(64))) = input {
            let mut reply = [0; 64];
            reply[..2].copy_from_slice(&request[..2]);
            let n = request[2] as usize;
            let result = if n <= 61 {
                ctap.env().manage(request[0], &request[3..3 + n])
            } else {
                vec![0x27]
            };
            reply[2] = result[0];
            reply[3] = (result.len() - 1) as u8;
            reply[4..3 + result.len()].copy_from_slice(&result[1..]);
            if !matches!(
                block_on(with_timeout(
                    Duration::from_secs(1),
                    management.write(&reply)
                )),
                Ok(Ok(()))
            ) {
                ctap.env().reset = NORMAL;
                clear_receipt();
            }
        } else if let Ok(Either::Second(Ok(64))) = input {
            let replies = ctap.process_hid_packet(&buf, Transport::MainHid);
            if ctap.env().processing.take().is_some() {
                ctap_tx::idle();
            }
            for packet in replies {
                if ctap.env().send(&packet, UsbEndpoint::MainHid).is_err() {
                    break;
                }
            }
        }
        if ctap.env().reset != NORMAL {
            // Give the host the result immediately and keep the release cue visible.
            let delay = if ctap.env().reset == UPDATE {
                1200
            } else {
                100
            };
            embassy_time::block_for(Duration::from_millis(delay));
            reboot(ctap.env().reset)
        }
        if ctap.should_wink() {
            blink(0x080008, 250)
        } else if ctap.env().touch.read().is_none() {
            blink(RED, 500)
        } else {
            led(0)
        }
    }
}

struct Device {
    hid: ctap_tx::Reader,
    processing: Option<[u8; 4]>,
    rng: Rng<'static, Blocking>,
    touch: TouchSensor,
    gesture: Gesture,
    prompt_start: u64,
    color: u32,
    store: Store,
    reset: u32,
    lock_warning_until: Option<u64>,
    soft: bool,
}

impl rand_core::TryRng for Device {
    type Error = core::convert::Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        Ok(self.rng.blocking_next_u32())
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        Ok(self.rng.blocking_next_u64())
    }

    fn try_fill_bytes(&mut self, b: &mut [u8]) -> Result<(), Self::Error> {
        self.rng.blocking_fill_bytes(b);
        Ok(())
    }
}

impl rand_core::TryCryptoRng for Device {}

impl opensk::api::rng::Rng for Device {}

impl Clock for Device {
    type Timer = u64;

    fn make_timer(&mut self, ms: usize) -> u64 {
        Instant::now().as_millis() + ms as u64
    }

    fn is_elapsed(&mut self, t: &u64) -> bool {
        Instant::now().as_millis() >= *t
    }
}

impl HidConnection for Device {
    fn send(&mut self, b: &[u8; 64], _: UsbEndpoint) -> CtapResult<()> {
        if ctap_tx::send(*b) {
            Ok(())
        } else {
            Err(Ctap2StatusCode::CTAP2_ERR_VENDOR_HARDWARE_FAILURE)
        }
    }

    fn recv(&mut self, b: &mut [u8; 64], ms: usize) -> CtapResult<RecvStatus> {
        match block_on(with_timeout(
            Duration::from_millis(ms as u64),
            self.hid.read(b),
        )) {
            Ok(Ok(64)) => Ok(RecvStatus::Received(UsbEndpoint::MainHid)),
            Err(_) => Ok(RecvStatus::Timeout),
            _ => {
                embassy_time::block_for(Duration::from_millis(5));
                Err(Ctap2StatusCode::CTAP2_ERR_VENDOR_HARDWARE_FAILURE)
            }
        }
    }
}

impl UserPresence for Device {
    fn check_init(&mut self) {
        // OpenSK sends its own UP_NEEDED reports while waiting for a touch.
        ctap_tx::idle();
        self.gesture = Gesture::default();
        self.prompt_start = Instant::now().as_millis();
        led(self.color)
    }

    fn wait_with_timeout(&mut self, b: &mut [u8; 64], ms: usize) -> UserPresenceWaitResult {
        let end = self.make_timer(ms);
        loop {
            let elapsed = Instant::now().as_millis() - self.prompt_start;
            led(prompt_color(self.color, elapsed));
            if self
                .gesture
                .sample(Instant::now().as_millis(), self.touch.read(), 30)
            {
                pulse(GREEN, 130);
                return Ok((Ok(()), RecvStatus::Timeout));
            }
            if self.is_elapsed(&end) {
                return Ok((Err(UserPresenceError::Timeout), RecvStatus::Timeout));
            }
            let r = self.recv(b, 3)?;
            if matches!(r, RecvStatus::Received(_)) {
                return Ok((Err(UserPresenceError::Timeout), r));
            }
        }
    }

    fn check_complete(&mut self) {
        if let Some(cid) = self.processing {
            ctap_tx::processing(cid);
        }
        led(0)
    }
}

struct Sink;

impl core::fmt::Write for Sink {
    fn write_str(&mut self, _: &str) -> core::fmt::Result {
        Ok(())
    }
}

impl key_store::Helper for Device {}

// Reserved RAM above the 48-byte update digest survives the DFU, trial
// and confirmation software resets. Never expose its contents on read.
const RECEIPT: usize = MAIL + 64;

fn clear_receipt() {
    for i in 0..4 {
        wr(RECEIPT + 4 * i, 0);
    }
}

impl Env for Device {
    type Rng = Self;
    type Clock = Self;
    type KeyStore = Self;
    type Persist = Store;
    type UserPresence = Self;
    type HidConnection = Self;
    type Customization = CustomizationImpl;
    type Write = Sink;
    type Crypto = opensk::api::crypto::software_crypto::SoftwareCrypto;

    fn rng(&mut self) -> &mut Self {
        self
    }

    fn key_store(&mut self) -> &mut Self {
        self
    }

    fn user_presence(&mut self) -> &mut Self {
        self
    }

    fn clock(&mut self) -> &mut Self {
        self
    }

    fn hid_connection(&mut self) -> &mut Self {
        self
    }

    fn persist(&mut self) -> &mut Store {
        &mut self.store
    }

    fn write(&mut self) -> Sink {
        Sink
    }

    fn customization(&self) -> &CustomizationImpl {
        &CustomizationImpl {
            max_supported_resident_keys: 192,
            ..DEFAULT_CUSTOMIZATION
        }
    }

    fn boots_after_soft_reset(&self) -> bool {
        self.soft
    }

    fn firmware_version(&self) -> Option<u64> {
        Some(release_status(rd, RUNNING)[0] as u64)
    }

    // Keep maintenance requests on the dedicated vendor HID interface.
    fn process_vendor_command(&mut self, b: &[u8], channel: Channel) -> Option<Vec<u8>> {
        self.color = if b.first() == Some(&1) {
            0x000030
        } else {
            YELLOW
        };
        let Channel::MainHid(cid) = channel;
        self.processing = Some(cid);
        ctap_tx::processing(cid);
        None
    }
}

impl Device {
    fn manage(&mut self, op: u8, data: &[u8]) -> Vec<u8> {
        let denied = || vec![0x27];
        // Only the next management request may acknowledge the warning.
        let warning = self.lock_warning_until.take();
        match (op, data) {
            (0, []) => {
                let mut r = vec![0];
                for value in release_status(rd, RUNNING) {
                    r.extend(value.to_le_bytes());
                }
                r.push(locked() as u8);
                r.push((RUNNING == SLOT_B) as u8);
                r
            }
            (1 | 2, []) => {
                let key = crate::release_key::RELEASE_KEY;
                let mut r = vec![0];
                r.extend_from_slice(if op == 1 { &key[..49] } else { &key[49..] });
                r
            }
            (3, token) if token.len() == 16 => {
                let matches = token.iter().any(|b| *b != 0)
                    && token
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .enumerate()
                        .all(|(i, c)| *c == rd(RECEIPT + 4 * i).to_le_bytes());
                if !matches {
                    return denied();
                }
                clear_receipt();
                vec![0]
            }

            (0x10, id) => {
                let Ok(id) = <&[u8; 48]>::try_from(id) else {
                    return denied();
                };
                if let Err(error) = self.authorize_update() {
                    pulse(RED, 400);
                    return vec![error as u8];
                }
                write_mail(id);
                self.reset = UPDATE;
                self.issue_receipt()
            }

            (0x11 | 0x12, b"SWD") => {
                if locked() {
                    return denied();
                }
                let Some(code) = lock_request(rd(0x10000100), rd(0x10000104)) else {
                    return denied();
                };
                if code == LOCK_BASIC && op == 0x11 {
                    self.lock_warning_until = Some(self.make_timer(60_000));
                    return vec![0x2b];
                }
                if op == 0x12
                    && (code != LOCK_BASIC || !warning.is_some_and(|t| !self.is_elapsed(&t)))
                {
                    return denied();
                }
                if !self.authorize_lock() {
                    return denied();
                }
                self.reset = code;
                self.issue_receipt()
            }
            _ => denied(),
        }
    }
}

impl Device {
    fn issue_receipt(&mut self) -> Vec<u8> {
        let mut reply = vec![0; 17];
        self.rng.blocking_fill_bytes(&mut reply[1..]);
        for (i, &c) in reply[1..].as_chunks::<4>().0.iter().enumerate() {
            wr(RECEIPT + 4 * i, u32::from_le_bytes(c));
        }
        reply
    }

    fn authorize_update(&mut self) -> CtapResult<()> {
        let mut action = Gesture::default();
        let deadline = self.make_timer(20_000);
        let mut previous = None;
        let mut phase_start = 0;

        while !self.is_elapsed(&deadline) {
            let now = Instant::now().as_millis();
            let pressed = self.touch.read();
            let phase = action.update_phase(now, pressed);
            if previous != Some(phase) {
                phase_start = now;
                previous = Some(phase);
            }

            if phase == UpdatePhase::Approved {
                led(GREEN);
                return Ok(());
            }
            led(if phase.purple_on(now - phase_start, pressed) {
                PURPLE
            } else {
                0
            });

            embassy_time::block_for(Duration::from_millis(5));
        }
        Err(Ctap2StatusCode::CTAP2_ERR_USER_ACTION_TIMEOUT)
    }

    fn authorize_lock(&mut self) -> bool {
        let mut action = Gesture::default();
        let deadline = self.make_timer(20000);
        while !self.is_elapsed(&deadline) {
            blink(RED, 90);
            if action.sample(Instant::now().as_millis(), self.touch.read(), 8000) {
                pulse(GREEN, 150);
                return true;
            }
            if !matches!(self.recv(&mut [0; 64], 5), Ok(RecvStatus::Timeout)) {
                break;
            }
        }
        pulse(RED, 200);
        false
    }
}
