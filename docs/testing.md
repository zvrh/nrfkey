# Testing NRFKey

[Overview](../README.md) / [Build environment](build.md) / [Hardware](hardware.md)

## Offline checks

Run from the repository root after setting up the toolchain. No device or deployment key is required.

~~~bash
cargo fmt --check --package nrfkey
cargo fmt --check --manifest-path tests/sim/Cargo.toml
uv run scripts/test.py
~~~

The first build may download dependencies. For a fully cached workspace, set `export CARGO_NET_OFFLINE=true UV_OFFLINE=1` before running the tests.

| Suite | Coverage |
| --- | --- |
| [Host tests](../tests/test_host.py) | Simulated SSH agent with temporary P-384 keys, wrong identity rejection, bootloader key embedding, image and bundle verification, tamper rejection, lock confirmation option and HID packet boundaries |
| [Rust simulator](../tests/sim/src/main.rs) | Slot transitions in both directions, missing confirmation, corrupted data, version rules, touch timing, storage compaction and authenticated reads |

The host suite runs the release command with both a key name and a public key file. Each run must use one agent connection and issue exactly one signing request for the 136-byte manifest. Tests compare the two slot signatures, check that the bundle carries only one header and verify that each USB image contains exactly 512 bytes plus its own aligned payload. The simulator rejects a modified digest for either slot before erasing the destination.

The simulated updater reads the release key over HID for both slot directions. A malformed point or a different valid key must stop the update before the touch request.

The test build writes fixtures under `target/test-data/`. Never deploy those images. The storage stress test uses 192 synthetic records. Real credential capacity depends on record size.

## Read-only USB checks

Connect a single provisioned key in normal mode. Close other FIDO clients. Use an elevated terminal if Windows denies raw HID access.

~~~bash
uv run tools/device.py status
uv run -m tests.usb_smoke
~~~

Compare the reported slot and version pair with the expected deployment. The [smoke test](../tests/usb_smoke.py) reads GetInfo, exercises 8-, 256- and 1024-byte PING messages and reads GetInfo again to check that the protocol version list is stable.

## Touch and LED checks

Plug in the key while touching the electrode. Hold through a prompt, release for 200 ms and touch again. Verify that only the second touch authorizes the request. Repeat with a light touch and a firm touch. Check for 200 us high pulses on P0.31. With a low-capacitance probe, verify that P0.30 rises later during touch but still before P0.31 falls. Probe loading can change the delay. Verify that idle and pre-held touches never approve a new prompt. Interrupt the sense signal during a hold and verify that authorization requires a fresh release and a full hold after recovery.

~~~bash
uv run -m tests.usb_smoke --selection
~~~

1. Keep the sensor released. Expect flashing yellow while the host waits and cancellation after about 10 seconds.
2. Run the command again. Touch once after the prompt starts. Expect a brief green pulse and a successful selection.
3. Open the operating system's security key manager separately. Verify that the LED is visible throughout the selection prompt and returns to idle after cancellation.
4. Use a disposable account to test WebAuthn registration and sign-in. Compare the prompts with the [LED guide](hardware.md). Confirm success in the client.

## Release checklist

Use a dedicated test board and disposable credentials for recovery tests. Keep an independent sign-in method available.

- Provision a blank board and verify slot A, USB enumeration and the expected version pair.
- Start an update while holding the sensor. Verify amber and no authorization. Release until purple flashes, then press once. Expect solid purple, followed by green and `Release now` after 5 continuous seconds. Confirm that an early release resets the timer and a timeout never starts DFU.
- Enroll a test credential and configure a PIN. Perform signed [USB updates](upgrade.md) in both directions and verify that the credential and PIN still work.
- Reinstall the same signed bundle twice and verify that the active slot changes each time. Confirm rejection of a modified bundle and a lower security number. Verify one signing request with your deployed agent and measure the USB transfer for each slot.
- Interrupt a test transfer and verify that the confirmed image still boots. Test failed trial recovery separately.
- Test [debug protection](security.md) only on supported hardware designated for destructive testing. Recovery erases credentials.

Record the source revision, toolchain, chip revision, slot, version pair, steps and observed behavior. Remove PINs, account identifiers, private keys and raw memory contents before sharing reports.
