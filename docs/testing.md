# Testing NrfKey

[Overview](../README.md) / [Build environment](build.md) / [Hardware](hardware.md)

## Windows login diagnostics

Run the [local WebAuthn test](../tests/windows_assertion.py) from the repository root. Choose the same USB security key for registration and login. Enter a PIN only in the Windows Security dialog if prompted.

~~~bash
uv run tests/windows_assertion.py --alg ES384
uv run tests/windows_assertion.py --alg ES256
~~~

Each run requests a non-discoverable credential for `nrfkey.test` and verifies the assertion locally with Python FIDO2. The test keeps the credential ID in memory and does not contact a website. It can advance the authenticator counter. It does not test an existing passkey or require deleting one.

To exercise PIN verification with a discoverable credential, run `uv run tests/windows_assertion.py --alg ES384 --resident`. This creates a persistent test passkey. Remove only that test entry through credential management when finished.

If Windows returns a signature, the test prints its length before verification. A failure before that line means the test did not reach signature verification. If local verification passes but a website rejects login, compare the site's stored COSE algorithm and curve with the registration output. ES384 uses algorithm -35, curve 2 and 48-byte coordinates. Verify the DER signature using ECDSA with SHA-384 over the exact authenticator data followed by the 32-byte SHA-256 hash of the original client data JSON.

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
| [Host tests](../tests/test_host.py) | Simulated SSH agent with temporary P-384 keys, wrong identity rejection, bootloader key embedding, image and bundle verification, tamper rejection, BOOT signing |
| [WebHID tests](../tests/web.mjs) | Browser package verification, receipts and HID packet boundaries |
| [Rust simulator](../tests/sim/src/main.rs) | Slot transitions through both slots, missing confirmation, corrupted data, version rules, touch timing, storage compaction and authenticated reads |
| [Assertion verification](../tests/test_assertions.py) | Python FIDO2 verifies OpenSK self-attestation and login signatures for ES256 and ES384, including PIN protocols 1 and 2 with protected discoverable credentials. The host test uses OpenSK's test environment and does not exercise USB or board flash. |

The host suite uses a temporary SSH agent, checks the 200-byte signing request and checks that a release produces exactly two files. The WebHID tests compare the installed images byte-for-byte with Python fixtures and exercise BOOT-only, APP-only and combined update plans. The simulator rejects a modified digest before erasing the destination.

[Flash fault tests](../tests/sim/src/faults.rs) replay each byte prefix of root provisioning and interrupt individual flash operations during PIN updates, deletion and page recycling in both hot maps. They check independent pools, tag damage, read-only trials and deletion when full. Set `NRFKEY_STRESS=1` when running the suite for 100,000 counter updates plus 20,000 PIN changes. The simulator counts page erases and compares the entire cold region byte for byte. It does not model electrical brownouts, erase timing or physical RAM retention. Verify those separately on a disposable board.

The WebHID simulator checks status decoding, wrong keys, mismatched slots, invalid receipts, tampered files and incorrect acknowledgments. Test the browser device chooser and USB re-enumeration separately on hardware.

The test build writes fixtures under `target/test-data/`. Never deploy those images. The storage stress test uses 192 synthetic records. Real credential capacity depends on record size.

## Read-only USB checks

Connect a single provisioned key in normal mode. Close other FIDO clients. Use an elevated terminal if Windows denies raw HID access.

~~~bash
uv run -m tests.usb_smoke
~~~

In the WebHID console compare the reported slot and version pair with the expected deployment. The [smoke test](../tests/usb_smoke.py) reads GetInfo, exercises 8-, 256- and 1024-byte PING messages and reads GetInfo again to check that the protocol version list is stable.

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
- Start an update while holding the sensor. Verify fast purple flashes and no authorization. Release until purple flashes slowly, then press once. Expect solid purple, followed by green after 5 continuous seconds. Confirm that an early release resets the timer and a timeout never starts DFU.
- Enroll a test credential and configure a PIN. Perform signed [USB updates](upgrade.md) through both slots and verify that the credential and PIN still work.
- Select the installed release ZIP and verify both buttons are disabled. Confirm rejection of a modified bundle and a lower security number. Verify the single signing request with your deployed agent and measure the USB transfer for each slot.
- Apply a signed BOOT package. Confirm the BOOT version advances, APP slot stays fixed and existing credentials still work. Verify recovery after interruption during copying.
- Interrupt a test transfer and verify that the confirmed image still boots. Test failed trial recovery separately. Check flashing cyan while waiting for DFU, solid cyan during transmission, white at commit and a green startup pulse.
- Test [debug protection](security.md) only on hardware designated for destructive testing. For basic protection, cancel the second prompt first and verify that the device stays unlocked. Recovery erases credentials.

Record the source revision, toolchain, chip revision, slot, version pair, steps and observed behavior. Remove PINs, account identifiers, private keys and raw memory contents before sharing reports.
