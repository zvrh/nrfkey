//! Keep USB responsive while synchronous OpenSK operations occupy thread mode.
use super::{Driver, EXEC, Hid, HidReader, HidWriter};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Duration, with_timeout};
use opensk::ctap::hid::{CtapHidCommand, KeepaliveStatus};

pub type Reader = HidReader<'static, Driver, 64>;

enum Request {
    Processing([u8; 4]),
    Idle,
    Report([u8; 64]),
}

// One thread-mode producer. Only state changes may coalesce. A report blocks
// the producer until the sole IN endpoint owner acknowledges its write.
static REQUEST: Signal<CriticalSectionRawMutex, Request> = Signal::new();
static SENT: Signal<CriticalSectionRawMutex, bool> = Signal::new();

pub fn start(hid: Hid) -> Reader {
    let (reader, writer) = hid.split();
    EXEC.spawner().spawn(run(writer).unwrap());
    reader
}

pub fn processing(cid: [u8; 4]) {
    REQUEST.signal(Request::Processing(cid));
}

pub fn idle() {
    REQUEST.signal(Request::Idle);
}

pub fn send(packet: [u8; 64]) -> bool {
    REQUEST.signal(Request::Report(packet));
    embassy_futures::block_on(SENT.wait())
}

#[embassy_executor::task]
async fn run(mut writer: HidWriter<'static, Driver, 64>) {
    let mut channel: Option<[u8; 4]> = None;
    let interval = Duration::from_millis(80);
    loop {
        let request = if let Some(cid) = channel {
            match with_timeout(interval, REQUEST.wait()).await {
                Ok(request) => request,
                Err(_) => {
                    // No heap allocations in interrupt context.
                    let mut packet = [0; 64];
                    packet[..4].copy_from_slice(&cid);
                    packet[4] = 0x80 | CtapHidCommand::Keepalive as u8;
                    packet[6] = 1;
                    packet[7] = KeepaliveStatus::Processing as u8;
                    let _ = with_timeout(interval, writer.write(&packet)).await;
                    continue;
                }
            }
        } else {
            REQUEST.wait().await
        };
        match request {
            Request::Processing(cid) => channel = Some(cid),
            Request::Idle => channel = None,
            Request::Report(packet) => {
                channel = None;
                let result = with_timeout(Duration::from_secs(2), writer.write(&packet)).await;
                SENT.signal(matches!(result, Ok(Ok(()))));
            }
        }
    }
}
