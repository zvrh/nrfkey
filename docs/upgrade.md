# Web console and USB updates

[Overview](../README.md) / [Build and sign](build.md) / [简体中文](upgrade.zh-CN.md)

From the repository root, start a local server accessible only from this computer.

```bash
uv run python -m http.server 8000 --bind 127.0.0.1 --directory web
```

Open [NrfKey](http://127.0.0.1:8000/) in desktop Chrome or Edge. You can also serve the page from a trusted HTTPS site. The browser communicates directly with the device over WebHID and verifies firmware files locally. Grant device access only to a page you trust.

## Update BOOT and APP

1. Connect one NrfKey and click **连接设备** (Connect device). The console reads the release public key from the device, uses it to verify the package signature and checks the key again after restart.
2. Select the `nrfkey-<version>.zip` from a [signed build](build.md). Leave it compressed. The browser verifies the signature, target addresses and digests of all three images. Component versions determine which updates are available.
3. If both components need updates, start with **更新 BOOT** (Update BOOT). Confirm the prompt and release the sensor. Keep your finger off while the LED flashes purple rapidly. When it flashes slowly, touch and hold for five seconds. Solid purple means the device is timing your hold. Release on green. Touch authorization expires after 20 seconds.
4. Flashing cyan means the device is in DFU mode. No further touch is needed. If prompted, click **连接 NrfKey DFU** (Connect NrfKey DFU) and select that device in the browser. Solid cyan indicates transfer. White indicates verification and commit. Keep the tab in the foreground and the USB cable connected. DFU exits after 45 seconds of inactivity or 180 seconds in total.
5. The LED briefly turns green on startup. The console reconnects automatically. If it is still waiting after the LED goes out, click **立即重连** (Reconnect now) and select **NrfKey**. If the list is empty, close the chooser to resume automatic detection or try again. Wait for the console to check the versions, active slot, release key and one-time receipt.
6. If APP is still pending after BOOT succeeds, the console keeps the ZIP selected and shows the current release version. Click **更新 APP** (Update APP) and repeat touch and USB authorization. After a successful trial, the device switches the confirmed slot and the console displays the new release version.

If only one component needs an update, only its button is enabled. If the release version increases while both component counters stay unchanged, an APP trial commits the signed release metadata. Both buttons are disabled when the target release is already installed.

## Version rules

`Cargo.toml` defines the release in `package.version` and the three counters in `package.metadata.firmware` under `boot-version`, `app-version` and `security-version`. None of these values may decrease. After a BOOT update, the effective security fix version is the higher of the installed BOOT and confirmed APP values.

Use `nrfkey-<version>-factory.bin` only for [initial SWD flashing](flashing.md) or recovery.

## Update timing

After a successful update, open the browser developer console and look for the NrfKey timing entry. All values are in milliseconds.

| Field | What it measures |
| --- | --- |
| `enterDfuMs` | Entering DFU and opening its USB interface |
| `transferMs` | Sending the firmware |
| `commitMs` | Waiting for the commit acknowledgement and closing DFU |
| `restartAndReconnectMs` | Restarting and reopening the normal USB interface |
| `receiptMs` | Verifying device state and the one-time receipt |

Both connection intervals include USB enumeration and any time spent selecting the device manually. At APP commit, BOOT reuses only checks completed during the current DFU session. It verifies the images before the trial on the first restart and verifies them again before confirmation on the second. The console measures both restarts together.

## Power loss and recovery

**Page refresh.** Click **连接设备** (Connect device). If only **NrfKey DFU** appears, select it and leave the device connected. The console waits for the DFU idle timeout and then tries to reconnect to NrfKey. Refreshing clears the transfer session and receipt. Check the installed versions, select the ZIP again and authorize another transfer if needed.

**Device missing from the operating system.** Make sure no write is in progress. Wait for DFU to exit before unplugging and reconnecting the native USB data cable. An SWD probe alone cannot provide WebHID access.

**Interrupted update.** If the transfer did not commit, reconnect, check the versions and authorize another attempt if needed. If BOOT is installed and APP is pending, select the same ZIP and continue with APP. If power fails while copying BOOT, Stage 0 resumes the copy from the staging area at power-up. BOOT has no trial rollback. A correctly signed BOOT that fails to start may require SWD recovery.

**Full chip erase permanently deletes credentials, device keys, firmware and boot state.** Verify the target board, arrange an alternative sign-in method for each account and erase only if you need to reprovision the device. For an unlocked device, use `probe-rs erase --chip nRF52840_xxAA`. A locked device requires CTRL-AP ERASEALL through a debugger. Flash the factory image and enroll credentials again. See [debug protection](security.md).
