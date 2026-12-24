mod filter;

use core::cell::Cell;
use cortex_m::interrupt::{Mutex, free};
use embassy_nrf::{
    Peri,
    gpio::{Level, OutputDrive, Pull},
    gpiote::{InputChannel, InputChannelPolarity, OutputChannel, OutputChannelPolarity},
    peripherals::*,
    ppi::Ppi,
    timer::{Frequency, Timer},
};
use embassy_time::{Instant, Timer as Delay};
use filter::{END, Filter, SAMPLES, START};

pub(super) struct Hardware {
    pub drive: Peri<'static, P0_31>,
    pub sense: Peri<'static, P0_30>,
    pub timer: Peri<'static, TIMER2>,
    pub output: Peri<'static, GPIOTE_CH0>,
    pub input: Peri<'static, GPIOTE_CH1>,
    pub rise: Peri<'static, PPI_CH0>,
    pub capture: Peri<'static, PPI_CH1>,
    pub fall: Peri<'static, PPI_CH2>,
}

static LAST: Mutex<Cell<filter::History>> = Mutex::new(Cell::new(filter::History::EMPTY));

pub struct TouchSensor(Cell<u32>);

impl TouchSensor {
    // An absent or stale scan is neither a release nor proof of a continuing hold.
    pub fn read(&self) -> Option<bool> {
        let history = free(|cs| LAST.borrow(cs).get());
        history.read(Instant::now().as_millis(), &self.0)
    }
}

pub(super) fn start(hw: Hardware) -> TouchSensor {
    super::EXEC.spawner().spawn(sample(hw).unwrap());
    TouchSensor(Cell::new(0))
}

#[embassy_executor::task]
async fn sample(hw: Hardware) {
    let drive = OutputChannel::new(
        hw.output,
        hw.drive,
        Level::Low,
        OutputDrive::Standard,
        OutputChannelPolarity::Set,
    );
    let sense = InputChannel::new(hw.input, hw.sense, Pull::None, InputChannelPolarity::LoToHi);
    let timer = Timer::new(hw.timer);
    timer.set_frequency(Frequency::F16MHz);
    timer.cc(0).write(START);
    timer.cc(2).write(END);
    timer.cc(2).short_compare_stop();

    // Hardware times both drive edges and the sense capture independently of USB latency.
    let mut start = Ppi::new_one_to_one(hw.rise, timer.cc(0).event_compare(), drive.task_set());
    let mut capture = Ppi::new_one_to_one(hw.capture, sense.event_in(), timer.cc(1).task_capture());
    let mut end = Ppi::new_one_to_one(hw.fall, timer.cc(2).event_compare(), drive.task_clr());
    start.enable();
    capture.enable();
    end.enable();

    let mut edge = sense.event_in();
    let mut filter = Filter::default();
    let mut history = filter::History::EMPTY;
    loop {
        let mut ticks = [0; SAMPLES];
        for tick in &mut ticks {
            timer.clear();
            timer.cc(1).write(0);
            edge.clear();
            timer.start();
            Delay::after_micros(500).await;
            let captured = timer.cc(1).read();
            if edge.is_triggered() {
                *tick = captured;
            }
            Delay::after_millis(1).await;
        }
        let state = filter.update(ticks);
        history.push(Instant::now().as_millis(), state);
        free(|cs| LAST.borrow(cs).set(history));
        if state.is_none() && !filter.settling() {
            Delay::after_millis(100).await;
        }
    }
}
