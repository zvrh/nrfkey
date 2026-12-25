# Hardware and controls

[Overview](../README.md) / [First flash](flashing.md) / [USB tests](testing.md)

Use an nRF52840 board with a 32 MHz crystal, native USB data connection and SWD access. The firmware uses the internal low-frequency RC oscillator. It does not require a SoftDevice or use Bluetooth or NFC.

| Connection | Requirement |
| --- | --- |
| Native USB | Connect VBUS, D+, D- and ground according to the board design. A probe's USB port serves the debugger |
| P0.05 | Connect to DIN on one WS2812 RGB LED. Share ground and check the input threshold against the supply voltage |
| P0.31 | Capacitive drive output, low at rest |
| P0.30 | Capacitive sense input, rising edge capture without an internal pull |
| SWD | Connect SWDIO, SWDCLK, ground and target voltage reference. Leave the reset lead disconnected |

## GPIO supply and reset pin

Check the board schematic and confirm that all loads on VDD tolerate 3.3 V before flashing. The native USB VBUS connection alone does not establish how the MCU is powered.

| Supply mode | GPIO reference |
| --- | --- |
| High voltage (VDDH) | [Board initialization](../src/board.rs) requests 3.3 V through UICR.REGOUT0. Supply at least 3.6 V at VDDH to allow for the required 0.3 V drop |
| Normal voltage (VDD) | The external supply sets the GPIO voltage. Supply 3.3 V at VDD for 3.3 V logic. Firmware leaves REGOUT0 untouched |

Embassy may reset the MCU once after programming UICR. Firmware never erases UICR automatically. If the high-voltage regulator setting is incompatible, the application refuses touch input. See [register checks](flashing.md) and Nordic's [power supply specification](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/power.html), [UICR reference](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/uicr.html) and [pin assignments](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/pin.html).

## Capacitive sensing

Connect the electrode to the sense node and drive it through a resistor from P0.31. Choose the resistance for the electrode capacitance so both idle and touched rising edges fall inside the 200 us pulse. The first valid scan sets a provisional baseline. If you plug in the key while touching the electrode, release it briefly and touch again when prompted.

The [sampler](../src/board/touch.rs) runs in the application alongside USB. TIMER2 runs at 16 MHz. GPIOTE channels 0 and 1 and PPI channels 0 through 2 drive P0.31 high at 200 us, capture the P0.30 rising edge and drive P0.31 low at 400 us. The driver reads the capture after 500 us and waits another millisecond before repeating.

The [filter](../src/board/touch/filter.rs) takes the median of at least five valid captures per nine attempts. The idle baseline tracks small decreases at 1/8 of the error per scan and increases at 1/64. It freezes during detected contact. A drop of at least half the touch threshold suspends authorization. Five consecutive stable lower scans establish a new baseline from their median. The sensor keeps sampling at normal speed during calibration. A fresh 30 ms release is required before a new touch can count. Touch requires a delay increase of at least 12 ticks or one eighth of the baseline, whichever is greater. Release uses half that threshold.

An invalid scan cancels a hold and triggers a retry after 100 ms. Readings expire after 30 ms. Release the electrode and wait for a fresh prompt before trying again.

## LED signals

| Signal | Meaning and action |
| --- | --- |
| Brief blue followed by green | Startup. The LED turns off when idle |
| Flashing blue | Registration request. Release, then touch once |
| Flashing yellow | User presence or device selection. Release, then touch once |
| Brief green after a touch | Touch accepted. Check the host for the final result |
| Cyan | The host asked the key to identify itself |
| Fast purple flashes | A touch was already present or the hold was interrupted. Release fully and wait for slow purple flashes |
| Slow purple flashes before authorization | Ready for a new press. Touch only if you requested this update |
| Solid purple | Hold detected. Keep touching continuously for about 5 seconds |
| Solid green after holding | Release now. The authorization is complete and the device will restart |
| Fast red flashes | Debug lock request. Read the [lock procedure](security.md) before holding for 8 seconds |
| Flashing cyan in DFU | Waiting for the host. Select NrfKey DFU when prompted. No touch needed |
| Solid cyan in DFU | Receiving the image. Keep the device connected |
| White | Checking and committing the image. Wait for reboot and host confirmation |
| Brief red | Operation failed |
| Slow red flashes | Check the drive and sense signals and the high-voltage regulator setting |

A fresh touch requires 30 ms of stable release followed by 30 ms of contact. Standard prompts start lit and alternate 450 ms on with 250 ms off. Maintenance requests expire after 20 seconds. Releasing early restarts the hold timer. Ignore unexpected maintenance prompts and let them expire.

## Driver notes

The [LED driver](../src/board.rs) uses PWM0 and EasyDMA to transmit GRB data at 800 kHz. Each bit spans 20 ticks at 16 MHz, with a high time of 6 or 13 ticks. SEQ[0].REFRESH must be zero to avoid duplicating bits. The [gesture state machine](../src/app/gesture.rs) preserves the prompt phase across OpenSK keepalive intervals.
