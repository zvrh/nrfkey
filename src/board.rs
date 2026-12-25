use crate::flash::{rd, wr};
#[cfg(not(feature = "boot"))]
mod touch;
use embassy_nrf::{
    bind_interrupts,
    config::Reg0Voltage,
    interrupt::{self, InterruptExt},
    pac, peripherals,
    usb::{self, vbus_detect::HardwareVbusDetect},
};
use embassy_usb::class::hid::*;
#[cfg(not(feature = "boot"))]
pub use touch::TouchSensor;
#[cfg(not(feature = "boot"))]
pub mod ctap_tx;

bind_interrupts!(struct Irqs {
    USBD => usb::InterruptHandler<peripherals::USBD>;
    CLOCK_POWER => usb::vbus_detect::InterruptHandler;
});

type Driver = usb::Driver<'static, HardwareVbusDetect>;
pub type Hid = HidReaderWriter<'static, Driver, 64, 64>;
static EXEC: embassy_executor::InterruptExecutor = embassy_executor::InterruptExecutor::new();

#[unsafe(no_mangle)]
unsafe extern "C" fn EGU0_SWI0() {
    unsafe { EXEC.on_interrupt() }
}

// Only the built-in HID control handler, no user callbacks or shared mutable state.
struct Control(embassy_usb::UsbDevice<'static, Driver>);

unsafe impl Send for Control {}

#[embassy_executor::task]
async fn run(mut dev: Control) {
    dev.0.run().await
}

#[cfg(feature = "boot")]
type Interfaces = Hid;
#[cfg(not(feature = "boot"))]
type Interfaces = (Hid, Hid);

pub fn usb(dev: embassy_nrf::Peri<'static, peripherals::USBD>) -> Interfaces {
    use alloc::boxed::Box;

    let d = usb::Driver::new(dev, Irqs, HardwareVbusDetect::new(Irqs));
    let mut c = embassy_usb::Config::new(
        0xcafe,
        if cfg!(feature = "boot") {
            0x5285
        } else {
            0x5284
        },
    );
    c.product = Some(if cfg!(feature = "boot") {
        "NrfKey DFU"
    } else {
        "NrfKey"
    });
    c.manufacturer = Some("NrfKey");
    c.composite_with_iads = false;
    c.device_class = 0;
    c.device_sub_class = 0;
    c.device_protocol = 0;

    let mut b = embassy_usb::Builder::new(
        d,
        c,
        Box::leak(Box::new([0; 256])),
        Box::leak(Box::new([0; 128])),
        &mut [],
        Box::leak(Box::new([0; 128])),
    );

    const VENDOR: &[u8] = &[
        6, 0, 0xff, 9, 1, 0xa1, 1, 9, 2, 0x15, 0, 0x26, 255, 0, 0x75, 8, 0x95, 64, 0x81, 2, 9, 3,
        0x95, 64, 0x91, 2, 0xc0,
    ];
    let mut interface = |report_descriptor, poll_ms| {
        Hid::new(
            &mut b,
            Box::leak(Box::new(State::new())),
            Config {
                report_descriptor,
                request_handler: None,
                poll_ms,
                max_packet_size: 64,
                hid_subclass: HidSubclass::No,
                hid_boot_protocol: HidBootProtocol::None,
            },
        )
    };

    #[cfg(not(feature = "boot"))]
    let fido = interface(
        &[
            6, 0xd0, 0xf1, 9, 1, 0xa1, 1, 9, 0x20, 0x15, 0, 0x26, 255, 0, 0x75, 8, 0x95, 64, 0x81,
            2, 9, 0x21, 0x95, 64, 0x91, 2, 0xc0,
        ],
        5,
    );
    let management = interface(VENDOR, if cfg!(feature = "boot") { 1 } else { 5 });
    EXEC.spawner().spawn(run(Control(b.build())).unwrap());
    #[cfg(not(feature = "boot"))]
    return (fido, management);
    #[cfg(feature = "boot")]
    management
}

use core::sync::atomic::{AtomicU32, Ordering};

// The app (or the DFU loop) is the sole PWM0 owner. WS2812 retains a latched frame.
static LAST_GRB: AtomicU32 = AtomicU32::new(u32::MAX);

// PWM0, 16 MHz / 20 ticks. Falling edge at tick 6 or 13, GRB MSB first.
pub fn led(grb: u32) {
    if LAST_GRB.load(Ordering::Relaxed) == grb {
        return;
    }

    const P: usize = 0x4001c000;
    let mut seq = [0x8000u16; 26];
    for (i, bit) in seq[..24].iter_mut().enumerate() {
        *bit = 0x8000 | if grb & (1 << (23 - i)) != 0 { 13 } else { 6 }
    }

    wr(0x5000050c, 1 << 5);
    wr(0x50000518, 1 << 5);
    wr(P + 0x560, 5);

    wr(P + 0x504, 0);
    wr(P + 0x508, 20);
    wr(P + 0x50c, 0);
    wr(P + 0x510, 0); // DECODER: common, automatic
    wr(P + 0x514, 0); // LOOP: disabled

    wr(P + 0x520, seq.as_ptr() as u32);
    wr(P + 0x524, seq.len() as u32);
    // REFRESH counts *additional* periods. Its reset value of 1 duplicates each bit.
    wr(P + 0x528, 0);
    wr(P + 0x52c, 0);

    wr(P + 0x500, 1);
    wr(P + 0x110, 0);
    wr(P + 0x104, 0);
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
    wr(P + 8, 1);
    while rd(P + 0x110) == 0 {}
    wr(P + 4, 1);
    while rd(P + 0x104) == 0 {}
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
    wr(P + 0x500, 0);

    embassy_time::block_for(embassy_time::Duration::from_micros(350));
    LAST_GRB.store(grb, Ordering::Relaxed);
}

pub const UICR: usize = 0x10001208;
pub const GP: usize = 0x4000051c;
pub const REASON: usize = 0x40000400;
pub const MAIL: usize = 0x2003ff00;

// Mailbox values are whole words. Consume each word before the next read.
pub fn take_mail<const N: usize>(out: &mut [u8; N]) {
    const { assert!(N == 32 || N == 48) }
    let (words, _) = out.as_chunks_mut::<4>();
    for (i, word) in words.iter_mut().enumerate() {
        *word = rd(MAIL + 4 * i).to_le_bytes();
        wr(MAIL + 4 * i, 0);
    }
}

pub fn write_mail<const N: usize>(data: &[u8; N]) {
    const { assert!(N == 32 || N == 48) }
    let (words, _) = data.as_chunks::<4>();
    for (i, &word) in words.iter().enumerate() {
        wr(MAIL + 4 * i, u32::from_le_bytes(word));
    }
}

pub fn locked() -> bool {
    rd(UICR) & 255 == 0
}

pub fn init() -> embassy_nrf::Peripherals {
    let mut c = embassy_nrf::config::Config::default();
    c.hfclk_source = embassy_nrf::config::HfclkSource::ExternalXtal;

    // REG0 supplies the GPIO rail only in high-voltage mode. External VDD sets it otherwise.
    if high_voltage_mode() {
        c.dcdc.reg0_voltage = Some(Reg0Voltage::_3V3);
    }

    // Never let the HAL request SWD access on a provisioned or partially locked device.
    c.debug = if matches!(rd(UICR), 0xffff_ffff | 0x5a) {
        embassy_nrf::config::Debug::Allowed
    } else {
        embassy_nrf::config::Debug::NotConfigured
    };
    let p = embassy_nrf::init(c);
    interrupt::EGU0_SWI0.set_priority(interrupt::Priority::P3);
    EXEC.start(interrupt::EGU0_SWI0);
    p
}

fn high_voltage_mode() -> bool {
    pac::POWER.mainregstatus().read().mainregstatus() == pac::power::vals::Mainregstatus::High
}

#[cfg(not(feature = "boot"))]
pub struct AppHardware {
    pub touch: Option<TouchSensor>,
    pub rng: embassy_nrf::Peri<'static, peripherals::RNG>,
    pub usbd: embassy_nrf::Peri<'static, peripherals::USBD>,
    pub watchdog: embassy_nrf::wdt::WatchdogHandle,
}

#[cfg(not(feature = "boot"))]
pub fn init_app() -> AppHardware {
    let p = init();
    let watchdog = watchdog(p.WDT);
    let voltage_ok =
        !high_voltage_mode() || pac::UICR.regout0().read().vout() == pac::uicr::vals::Vout::_3v3;
    let touch = voltage_ok.then(|| {
        touch::start(touch::Hardware {
            drive: p.P0_31,
            sense: p.P0_30,
            timer: p.TIMER2,
            output: p.GPIOTE_CH0,
            input: p.GPIOTE_CH1,
            rise: p.PPI_CH0,
            capture: p.PPI_CH1,
            fall: p.PPI_CH2,
        })
    });
    AppHardware {
        touch,
        rng: p.RNG,
        usbd: p.USBD,
        watchdog,
    }
}

pub fn reboot(code: u32) -> ! {
    wr(REASON, rd(REASON));
    wr(GP, code);
    cortex_m::asm::dsb();
    cortex_m::peripheral::SCB::sys_reset()
}

pub const RED: u32 = 0x001400;
pub const GREEN: u32 = 0x300000;
#[cfg(not(feature = "boot"))]
pub const PURPLE: u32 = 0x001010;
#[cfg(feature = "boot")]
pub const DFU_CYAN: u32 = 0x100010;

#[cfg(not(feature = "boot"))]
pub const YELLOW: u32 = 0x303000;

pub fn blink(color: u32, half_ms: u64) {
    led(
        if (embassy_time::Instant::now().as_millis() / half_ms).is_multiple_of(2) {
            color
        } else {
            0
        },
    )
}

pub fn pulse(color: u32, ms: u64) {
    led(color);
    embassy_time::block_for(embassy_time::Duration::from_millis(ms));
    led(0)
}

pub fn watchdog(
    w: embassy_nrf::Peri<'static, peripherals::WDT>,
) -> embassy_nrf::wdt::WatchdogHandle {
    use embassy_nrf::wdt::{Config, Watchdog};
    let mut c = Config::default();
    c.timeout_ticks = 60 * 32768;
    let (_, [handle]) = Watchdog::try_new::<_, 1>(w, c).ok().unwrap();
    handle
}
