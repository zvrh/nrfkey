"""USB maintenance. Never opens the signing private key."""

import sys
import time
from base64 import b64decode, b64encode
from hashlib import sha256, sha384
from struct import pack, unpack, unpack_from

import hid
from cryptography.exceptions import InvalidSignature
from fido2.ctap import STATUS
from fido2.hid import CTAPHID, CtapHidDevice

if __package__:
    from . import fw
else:
    import fw


def normal():
    devices = [
        d
        for d in CtapHidDevice.list_devices()
        if (d.descriptor.vid, d.descriptor.pid) == (0xCAFE, 0x5284)
    ]
    if len(devices) != 1:
        for d in devices:
            d.close()
        if not devices and sys.platform == "win32":
            import ctypes

            if not ctypes.windll.shell32.IsUserAnAdmin():
                raise RuntimeError(
                    "No accessible NRFKey. If Device Manager shows HID-compliant fido, run this CLI in an administrator terminal (Windows restricts raw FIDO HID access)."
                )
        raise RuntimeError("Connect exactly one NRFKey in normal mode")
    return devices[0]


def command(dev, data, on_keepalive=None):
    res = dev.call(CTAPHID.CBOR, b"\x43" + data, on_keepalive=on_keepalive)
    if not res:
        raise ValueError("Empty response from the key")
    if res[0]:
        messages = {
            0x27: "Request denied. Release the sensor and retry when the key is ready.",
            0x2B: "Requires nRF52840 Rev 3",
            0x2D: "Request cancelled by the host.",
            0x2F: "Touch timed out. Retry with the sensor released until purple flashes.",
            0xF3: "USB communication failed while waiting for touch.",
        }
        raise ValueError(messages.get(res[0], f"Device error 0x{res[0]:02x}"))
    return res[1:]


def request_update(dev, image):
    holding = False

    def progress(status):
        nonlocal holding
        if status == STATUS.PROCESSING:
            holding = True
            print(
                "Touch detected. Keep holding until GREEN or 'Release now'.", flush=True
            )
        elif status == STATUS.UPNEEDED and holding:
            holding = False
            print(
                "Hold interrupted. Release fully, wait for flashing PURPLE and start again.",
                flush=True,
            )

    print(
        "Hands off first. Wait for flashing PURPLE, then hold for 5 seconds until GREEN.",
        flush=True,
    )
    receipt = command(
        dev, b"\x10" + sha384(image[: fw.HEADER]).digest(), on_keepalive=progress
    )
    print(
        "Release now. Update authorized. Waiting for the USB bootloader...", flush=True
    )
    return receipt


def status(dev):
    r = command(dev, b"\0")
    if len(r) != 10 or r[9] > 1:
        raise ValueError(
            "Unexpected status response. Check that the application and A/B bootloader are compatible."
        )
    return unpack("<IIBB", r)


def release_key(dev):
    try:
        point = command(dev, b"\x01")
    except ValueError as error:
        raise ValueError(
            "Device cannot report its firmware verification key. Check firmware compatibility."
        ) from error
    if len(point) != 97 or point[0] != 4:
        raise ValueError("Invalid firmware verification key from device")
    key = fw.public_point(point)
    blob = b64decode(fw.public_text(key).split()[1])
    fingerprint = b64encode(sha256(blob).digest()).decode("ascii").rstrip("=")
    print(f"Device release key: SHA256:{fingerprint}", flush=True)
    return key


def send_report(d, op, off, data=b""):
    report = pack("<BBHI", op, len(data), 0, off) + data
    if d.write(b"\0" + report.ljust(64, b"\0")) != 65:
        raise OSError("Short HID write")
    ack = bytes(d.read(64, 5000))
    if len(ack) != 64 or ack[0] or unpack_from("<I", ack, 4)[0] != off + len(data):
        raise OSError(f"Invalid DFU acknowledgement at {off}")


def transfer(image):
    for _ in range(60):
        paths = hid.enumerate(0xCAFE, 0x5285)
        if paths:
            break
        time.sleep(0.2)
    if not paths:
        raise RuntimeError(
            "Touch was accepted, but the bootloader did not appear. Check USB and run status."
        )
    if len(paths) != 1:
        raise RuntimeError("Expected exactly one NRFKey DFU HID")
    print("Bootloader connected. Transferring firmware...", flush=True)
    d = hid.device()
    d.open_path(paths[0]["path"])
    try:
        # Send the header separately so the device can verify it before receiving the body.
        for start, end in ((0, fw.HEADER), (fw.HEADER, len(image))):
            for off in range(start, end, 56):
                send_report(d, 1, off, image[off : min(off + 56, end)])
        send_report(d, 2, len(image))
        print("Transfer complete. Waiting for verification and restart...", flush=True)
    finally:
        d.close()


def confirm_version(release, security, target_release, target_security):
    if target_security < security:
        raise ValueError(
            f"Security downgrade rejected: {security} -> {target_security}"
        )
    if target_release > release:
        return

    action = "Reinstall" if target_release == release else "Roll back"
    print(
        f"Release {release} -> {target_release}, security {security} -> {target_security}"
    )
    if target_security > security:
        print(
            f"After confirmation, security levels below {target_security} will be blocked."
        )
    try:
        answer = input(f"{action} firmware? [y/N] ")
    except (EOFError, KeyboardInterrupt):
        answer = ""
    if answer.strip().lower() not in ("y", "yes"):
        raise RuntimeError("Update cancelled. No firmware was written.")


def maintain(args):
    dev = normal()
    try:
        v, s, locked, slot = status(dev)
        print(
            f"Slot {chr(65 + slot)}, release {v}, security {s}, UICR lock configured: {bool(locked)}"
        )
        match args:
            case ["status"]:
                return

            case ["lock", "--confirm-erase-to-unlock"]:
                if locked:
                    return
                print(
                    "SWD lock. Unlock requires full erase. Release, then hold RED for 8 s.",
                    flush=True,
                )
                key = release_key(dev)
                receipt = command(dev, b"\x11SWD")
                expected = (v, s, 1, slot)
                image = None

            case ["update", file]:
                key = release_key(dev)
                (nv, ns), images = fw.verify_bundle(
                    fw.read_limited(file, fw.MAX_BUNDLE), key
                )
                image = images[1 - slot]
                confirm_version(v, s, nv, ns)
                if hid.enumerate(0xCAFE, 0x5285):
                    raise RuntimeError("Disconnect existing DFU device")
                print(
                    f"Target slot {chr(66 - slot)} {nv}/{ns}.",
                    flush=True,
                )
                receipt = request_update(dev, image)
                expected = (nv, ns, locked, 1 - slot)
            case _:
                raise ValueError(
                    "Use status | update BUNDLE | lock --confirm-erase-to-unlock"
                )
    finally:
        dev.close()
    if receipt and (len(receipt) != 16 or not any(receipt)):
        raise ValueError("Invalid maintenance receipt")
    if image is not None:
        transfer(image)
    for _ in range(90):
        time.sleep(1)
        try:
            dev = normal()
            try:
                if status(dev) == expected:
                    if release_key(dev) != key:
                        raise ValueError("Release key changed after restart")
                    if not receipt:
                        raise ValueError(
                            "Legacy firmware: version and key match, device identity unverified. Check status before retrying."
                        )
                    try:
                        result = command(dev, b"\x03" + receipt)
                    except ValueError as error:
                        raise ValueError(
                            "Maintenance receipt rejected. Check the connected device and firmware version."
                        ) from error
                    if result:
                        raise ValueError("Unexpected receipt response")
                    print("Confirmed", expected)
                    return
            finally:
                dev.close()
        except (OSError, RuntimeError):
            pass
    raise RuntimeError("Change not confirmed. Reconnect and check status.")


if __name__ == "__main__":
    try:
        maintain(sys.argv[1:])
    except InvalidSignature:
        sys.exit(
            "The bundle signature does not match the connected device's release key."
        )
    except (OSError, ValueError, RuntimeError) as error:
        sys.exit(str(error))
