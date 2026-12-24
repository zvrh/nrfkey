# USB updates and recovery

[Overview](../README.md) / [Build and sign](build.md) / [Security](security.md)

USB updates replace the application in the inactive slot. They preserve the bootloader and its verification key. A blank board requires [initial SWD provisioning](flashing.md).

> **Compatibility**
>
> The installed bootloader must support the shared [release manifest](architecture.md#shared-release-manifest). A bootloader that expects individually signed applications cannot accept this bundle. USB updates cannot replace the bootloader. Before reprovisioning over SWD, arrange alternative account access and plan for credential loss.

## Choose a compatible release

The shared manifest carries two positive integers for the entire release. The **release number** identifies the application build. The **security number** sets the minimum security level after the trial succeeds.

| Incoming version compared with the confirmed version | Decision |
| --- | --- |
| Same security number, different release number | Accept, including a lower release number |
| Higher security number | Accept, even if the release number decreases |
| Lower security number | Reject |
| Identical pair | Accept, including a reinstall of the same signed bundle |

These rules apply after signature, board and slot checks. Increase the security number when a vulnerable release must become ineligible. For traceability, assign a distinct release number to each published build. An identical version pair is allowed even if the signed payloads differ. The device keeps the current state and transition data without a permanent release history.

## Confirm a reinstall or rollback

After verifying the bundle, the CLI compares the release and security numbers. A lower security number is always rejected. If the release number stays the same or decreases, the CLI shows both transitions and asks `Reinstall firmware? [y/N]` or `Roll back firmware? [y/N]`. This also applies when the security number increases. Once confirmed by the bootloader, the higher security floor prevents a return to lower security levels.

Type `y` or `yes` to proceed. Enter, any other answer, Ctrl+C or end of input cancels before the touch prompt. A higher release number skips the terminal question. Physical authorization is still required for every installation.

Run the same update command with the signed bundle again. No force flag is required. Confirm the touch prompt and check that the active slot changes. Reinstallation uses the inactive slot and the normal trial boot process. A failed trial restores the previously confirmed slot. The bootloader must support same-version installation.

## Install an update

1. Obtain the signed `.ab` bundle from the publisher. The installed application must support the release key query. No local public key file or SSH agent is required. Close other FIDO clients and connect exactly one key.
2. From the repository root, check the active slot, version pair and debug lock configuration. Windows may require an elevated terminal.

~~~bash
uv run tools/device.py status
~~~

3. Supply the bundle path. The [management CLI](../tools/device.py) reads the P-384 verification key from the connected device and verifies the manifest and both applications before requesting touch. Only the inactive slot receives a 512-byte header and its own payload.

~~~bash
read -r -p 'Path to the signed .ab bundle: ' bundle
uv run tools/device.py update "$bundle"
~~~

4. Compare the displayed SHA-256 fingerprint with the trusted release fingerprint. Check the target slot and version printed by the CLI. Keep your finger off the sensor until the LED flashes purple. Amber means you need to release first. Press once and keep holding while the LED is solid purple. After 5 continuous seconds the LED turns green for about 1.2 seconds. **Release as soon as you see green or the CLI prints `Release now`.** No second press is required. Stop if the LED flashes red.
5. Keep the key connected. It switches from FIDO HID to a dedicated USB update receiver, verifies the image and starts a trial. The CLI polls for confirmation for about 90 seconds after transfer.
   The CLI prints `Confirmed` only after matching status, the original release key and a one-time receipt. If either firmware lacks receipt support or power was lost, the CLI exits with an unconfirmed result even if the change succeeded. Verify the physical device and its status before retrying.
6. Run `status` again. Expect the opposite slot, the requested version pair and unchanged lock configuration.

## Recover from an interruption

- **Release key unavailable.** Check the installed application. For a device with a compatible shared-manifest bootloader but no key query, use its matching management client and trusted public key once to install an application with query support.
- **Hold interrupted.** A release before approval clears the timer. Wait for flashing purple, then hold again. The entire request expires after 20 seconds. If this repeats without lifting your finger, check that P0.30 rises within each P0.31 pulse throughout the hold. See [capacitive sensing](hardware.md#capacitive-sensing).
- **No confirmation yet.** The installed application controls the LED and touch feedback. When installing this behavior for the first time, keep the sensor released briefly after starting the command and hold until the CLI confirms authorization. An older application may only show a brief green pulse.
- **Authorized but the bootloader did not appear.** Release the sensor. Do not press again. Check USB enumeration, access permissions and the cable, then query status before retrying.
- **Transfer stopped.** The bootloader exits after 15 seconds of inactivity or 180 seconds total. Wait for normal enumeration and check status. A retry requires a new touch and starts at offset zero.
- **Old slot still active.** The transfer may have stopped before commit or the trial may have failed. Check the image and [boot state machine](architecture.md).
- **Host timed out.** Reconnect and read status before retrying. Confirm both the requested version and the switch to the opposite slot. Version numbers alone cannot confirm a reinstall. If neither USB interface appears, follow the [diagnostic steps](flashing.md) and preserve stored data.
