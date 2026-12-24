"""Read-only USB smoke test. Optional selection requests touch but never logs in."""

import argparse
from threading import Event, Timer

from fido2.ctap import CtapError
from fido2.ctap2 import Ctap2
from fido2.hid import CTAPHID

from tools.device import normal, status


def smoke(dev, selection=False):
    release, security, locked, slot = status(dev)
    print(f"NRFKey {release}/{security}, slot {'AB'[slot]}, UICR lock {bool(locked)}")
    ctap = Ctap2(dev)
    versions = ctap.info.versions
    print("Versions", versions, "algorithms", [a["alg"] for a in ctap.info.algorithms])
    if "FIDO_2_1" not in versions:
        raise RuntimeError("FIDO 2.1 missing")
    for length in (8, 256, 1024):
        data = bytes(i % 251 for i in range(length))
        if dev.call(CTAPHID.PING, data) != data:
            raise RuntimeError(f"PING mismatch at {length} bytes")
    if selection:
        cancel = Event()
        timer = Timer(10, cancel.set)
        print(
            "Watch the yellow LED. Touch or wait 10 seconds for cancellation.",
            flush=True,
        )
        timer.start()
        try:
            ctap.selection(event=cancel)
            print("Touch accepted")
        except CtapError as error:
            if not cancel.is_set() or error.code != CtapError.ERR.KEEPALIVE_CANCEL:
                raise
            print("Selection cancelled")
        finally:
            timer.cancel()
    if ctap.get_info().versions != versions:
        raise RuntimeError("GetInfo changed")
    print("GetInfo and HID PING passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--selection", action="store_true", help="request user presence"
    )
    args = parser.parse_args()
    key = normal()
    try:
        smoke(key, args.selection)
    finally:
        key.close()
