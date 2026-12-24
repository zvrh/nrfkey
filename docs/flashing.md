# First flash and troubleshooting

[Overview](../README.md) / [Hardware](hardware.md) / [Build and sign](build.md)

Use this procedure to provision a **blank board**. For a device that already holds credentials, use [USB updates](upgrade.md). Writing a factory image can destroy the device root secret and make existing credentials unusable.

## 1. Inspect the target

Install the probe-rs CLI and connect one supported SWD probe. Check [wiring and 3.3 V compatibility](hardware.md#gpio-supply-and-reset-pin) before powering the target. Run the following commands in Bash.

~~~bash
probe-rs list
probe-rs read --chip nRF52840_xxAA b32 0x10000100 2
probe-rs read --chip nRF52840_xxAA b32 0x10001200 3
~~~

The first read returns FICR PART and VARIANT. Expect PART 0x00052840. The second returns PSELRESET[0], PSELRESET[1] and APPROTECT. The first two must disconnect reset from P0.18. Erased entries read 0xFFFFFFFF. If debug reads fail, check the wiring and [debug protection](security.md) before proceeding.

The root page and credential banks must be blank for initial provisioning. See the [flash map](architecture.md). A previously used board may contain data outside the factory image.

> **Data loss**
>
> Only erase a disposable board after confirming its identity and that no credentials need to be recovered. A full erase destroys the device secret, credentials, firmware and boot state. Never use erase as a routine troubleshooting step.

For an unlocked board that explicitly needs a full erase, run `probe-rs erase --chip nRF52840_xxAA` separately.

## 2. Program the factory image

Use the release directory printed by the [build script](build.md). Verify the image provenance before flashing. If the publisher supplies a trusted SHA-256 digest, compare it with the value below.

~~~bash
read -r -p 'Path to the release directory: ' release
image="$release/factory.bin"
openssl dgst -sha256 "$image"
~~~

Proceed only after checking the selected file:

~~~bash
probe-rs download --chip nRF52840_xxAA --binary-format bin --base-address 0 --verify "$image" &&
  probe-rs reset --chip nRF52840_xxAA
~~~

First boot generates the device secret and initializes storage. Flash contents will change after reset. Allow time for an additional reset if Embassy programs UICR.

On an unlocked board, check the supply mode, regulator setting and reset mappings after startup.

~~~bash
probe-rs read --chip nRF52840_xxAA b32 0x40000640 1
probe-rs read --chip nRF52840_xxAA b32 0x10001304 1
probe-rs read --chip nRF52840_xxAA b32 0x10001200 2
~~~

In high-voltage mode (MAINREGSTATUS bit 0 set), the low three bits of REGOUT0 must be 5. In normal mode the external supply determines VDD. Bit 31 must be set in both PSELRESET words. Measure VDD with a meter to confirm the actual voltage.

## 3. Verify USB enumeration

Connect the board's native USB port with a data cable. Run the management CLI from the repository root in an elevated terminal if Windows restricts raw FIDO access.

~~~bash
uv run tools/device.py status
~~~

On Linux, grant your user access to both HID interfaces through the system device permissions for CAFE:5284 and CAFE:5285. Avoid running the entire toolchain as root.

Expect USB ID `CAFE:5284`, slot A and the release and security numbers you signed. Continue with the [USB smoke tests](testing.md).

## Troubleshooting

| Symptom | Check |
| --- | --- |
| Only the probe appears | Check the native USB data cable, VBUS, D+/D- wiring, supply and 32 MHz crystal |
| Flash verifies but the key does not enumerate | Check the image origin, boot state and initial storage requirements. Programming a short image leaves later pages untouched |
| Slow red LED | Check both PSELRESET entries, disconnect the probe reset lead and check REGOUT0 in high-voltage mode |
| The CLI reports access denied | Close other FIDO clients and run the CLI in an elevated terminal. Keep the browser unprivileged |
| Only CAFE:5285 appears | Allow the update receiver to time out, then query status again |
| SWD reads fail | Check the voltage reference and lock state. Decline automatic recovery if data must be preserved |

On an unlocked target, `probe-rs read --chip nRF52840_xxAA b32 0xE000ED08 1` reads VTOR. Once the application is running, expect 0x20200 for A or 0x60200 for B.
