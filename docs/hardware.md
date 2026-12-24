# Hardware and controls

[Overview](../README.md) / [First flash](flashing.md) / [USB tests](testing.md)

Use an nRF52840 board with a 32 MHz crystal, native USB data connection and SWD access. The firmware uses the internal low-frequency RC oscillator. It does not require a SoftDevice or use Bluetooth or NFC.

| Connection | Requirement |
| --- | --- |
| Native USB | Connect VBUS, D+, D- and ground according to the board design. A probe's USB port serves the debugger |
| P0.05 | Connect to DIN on one WS2812 RGB LED. Share ground and check the input threshold against the supply voltage |
| P0.18 | Active-low input with an internal pull-up. Connect a momentary button to GND or use a compatible active-low touch output |
| SWD | Connect SWDIO, SWDCLK, ground and target voltage reference. Leave the reset lead disconnected |

## GPIO supply and reset pin

Check the board schematic and confirm that all loads on VDD tolerate 3.3 V before flashing. The native USB VBUS connection alone does not establish how the MCU is powered.

| Supply mode | GPIO reference |
| --- | --- |
| High voltage (VDDH) | [Board initialization](../src/board.rs) requests 3.3 V through UICR.REGOUT0. Supply at least 3.6 V at VDDH to allow for the required 0.3 V drop |
| Normal voltage (VDD) | The external supply sets the GPIO voltage. Supply 3.3 V at VDD for 3.3 V logic. Firmware leaves REGOUT0 untouched |

The [Embassy configuration](../Cargo.toml) enables `reset-pin-as-gpio`. Both UICR.PSELRESET mappings must be disconnected so P0.18 can operate as a digital input with a pull-up (high when released, low when pressed). Hardware reset through P0.18 is unavailable. A bare touch electrode requires external sensing circuitry.

Embassy may reset the MCU once after programming UICR. Firmware never erases UICR automatically. If an incompatible setting persists, the application refuses touch input. See [register checks](flashing.md) and Nordic's [power supply specification](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/power.html), [UICR reference](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/uicr.html) and [pin assignments](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/pin.html).

The [board driver](../src/board.rs) selects the touch pin in `init_app()`. Set `TouchButton::PRESSED` to `Level::Low` for active-low hardware or `Level::High` for active-high hardware. The driver selects the opposite pull direction automatically. All user presence and maintenance operations use `is_pressed()`.

## LED signals

| Signal | Meaning and action |
| --- | --- |
| Brief blue followed by green | Startup. The LED turns off when idle |
| Flashing blue | Registration request. Release, then touch once |
| Flashing yellow | User presence or device selection. Release, then touch once |
| Brief green after a touch | Touch accepted. Check the host for the final result |
| Cyan | The host asked the key to identify itself |
| Amber during an update request | A touch was already present. Release fully and wait for flashing purple |
| Flashing purple before authorization | Ready for a new press. Touch only if you requested this update |
| Solid purple | Hold detected. Keep touching continuously for about 5 seconds |
| Solid green after holding | Release now. The authorization is complete and the device will restart |
| Fast red flashes | Debug lock request. Read the [lock procedure](security.md) before holding for 8 seconds |
| Pulsing purple, then white | Update transfer and verification. Keep the device connected |
| Brief red | Operation failed |
| Slow red flashes | Check the P0.18 reset mappings and high-voltage regulator setting |

A fresh touch requires 30 ms of stable release followed by 30 ms of contact. Standard prompts start lit and alternate 450 ms on with 250 ms off. Maintenance requests expire after 20 seconds. Releasing early restarts the hold timer. Ignore unexpected maintenance prompts and let them expire.

## Driver notes

The [LED driver](../src/board.rs) uses PWM0 and EasyDMA to transmit GRB data at 800 kHz. Each bit spans 20 ticks at 16 MHz, with a high time of 6 or 13 ticks. SEQ[0].REFRESH must be zero to avoid duplicating bits. The [gesture state machine](../src/app/gesture.rs) preserves the prompt phase across OpenSK keepalive intervals.
