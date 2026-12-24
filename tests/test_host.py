"""Offline tests. Test signatures must never use a deployed trust root."""

import tomllib
from contextlib import chdir, closing, redirect_stdout
from hashlib import sha384
from io import StringIO
from pathlib import Path
from shutil import copytree
from struct import pack
from tempfile import TemporaryDirectory
from unittest.mock import patch

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import serialization as ser
from cryptography.hazmat.primitives.asymmetric import ec
from paramiko import Agent, ECDSAKey, Message

from scripts import build
from tools import device, fw
from tools.fw import factory, public_point, sign_bundle, split_bundle, verify


class AgentSocket:
    """Exercise Paramiko's real agent framing without contacting a user agent."""

    def __init__(self, key):
        self.key = key
        self.identities = [(key, "NRFKey firmware signing")]
        self.pending = b""
        self.requests = []

    def send(self, data):
        msg = Message(data[4:])
        op = msg.get_byte()[0]
        response = Message()
        if op == 11:
            response.add_byte(bytes([12]))
            response.add_int(len(self.identities))
            for identity, comment in self.identities:
                response.add_string(identity.asbytes())
                response.add_string(comment)
        else:
            assert op == 13 and msg.get_binary() == self.key.asbytes()
            header = msg.get_binary()
            assert len(header) == 136 and msg.get_int() == 0
            self.requests.append(header)
            response.add_byte(bytes([14]))
            response.add_string(bytes(self.key.sign_ssh_data(header)))
        body = bytes(response)
        self.pending = pack(">I", len(body)) + body
        return len(data)

    def recv(self, n):
        data, self.pending = self.pending[:n], self.pending[n:]
        return data

    def close(self):
        pass


if __name__ == "__main__":
    # Keep the simulator on the exact OpenSK source used by the firmware.
    firmware, simulator = (
        tomllib.loads(path.read_text(encoding="utf-8"))["dependencies"]["opensk"]
        for path in (Path("Cargo.toml"), Path("tests/sim/Cargo.toml"))
    )
    assert firmware["git"] == simulator["git"]
    assert firmware["rev"] == simulator["rev"]
    assert len(firmware["rev"]) == 40 and len(bytes.fromhex(firmware["rev"])) == 20

    key = ECDSAKey.generate(curve=ec.SECP384R1())
    pub = public_point(f"{key.get_name()} {key.get_base64()}".encode())
    lookup = AgentSocket(key)
    name = "NRFKey firmware signing"
    other = ECDSAKey.generate(curve=ec.SECP256R1())
    lookup.identities.insert(0, (other, "other"))
    with (
        patch("paramiko.agent.get_agent_connection", return_value=lookup),
        closing(Agent()) as agent,
    ):
        selected = fw.agent_public_key(agent, name)
        assert selected == pub
        for invalid in ("", name.lower(), "signing", "other"):
            try:
                fw.agent_public_key(agent, invalid)
            except ValueError:
                continue
            raise AssertionError(f"Unexpected identity selection for {invalid!r}")
    lookup.identities.append((key, name))
    with (
        patch("paramiko.agent.get_agent_connection", return_value=lookup),
        closing(Agent()) as agent,
    ):
        try:
            fw.agent_public_key(agent, name)
        except ValueError:
            pass
        else:
            raise AssertionError("duplicate identity accepted")
    assert not lookup.requests
    build.compile_images(Path("target/test-data/images"), selected)
    text_key = Path("target/test-data/images/dev.pub").read_bytes()
    assert text_key.startswith(b"ecdsa-sha2-nistp384 ") and text_key.isascii()
    assert public_point(text_key.rstrip() + b" user@host\r\n") == pub
    pem = key.verifying_key.public_bytes(
        ser.Encoding.PEM, ser.PublicFormat.SubjectPublicKeyInfo
    )
    assert public_point(pem) == public_point(text_key) == public_point(pub)
    try:
        public_point(text_key + text_key)
    except ValueError:
        pass
    else:
        raise AssertionError("ambiguous public key accepted")
    app = Path("target/test-data/images/app.bin").read_bytes()
    app_b = Path("target/test-data/images/app-b.bin").read_bytes()
    images = Path("target/test-data/images").resolve()

    # Exercise the actual release CLI without publishing a test identity to dist.
    def reuse_images(work, selected):
        assert selected == pub
        copytree(images, work)

    for source in (["--key-name", name], ["--public-key", str(images / "dev.pub")]):
        socket = AgentSocket(key)
        with (
            TemporaryDirectory() as temp,
            chdir(temp),
            patch.object(build, "ROOT", Path.cwd()),
            patch.object(build, "compile_images", reuse_images),
            patch(
                "sys.argv", ["build.py", *source, "--version", "8", "--security", "2"]
            ),
            patch(
                "paramiko.agent.get_agent_connection", return_value=socket
            ) as connect,
        ):
            build.main()
            connect.assert_called_once()
            out = Path("dist/release-8-2")
            bundle = (out / "release-8-2.ab").read_bytes()
            same_a, second = split_bundle(bundle, pub)
            assert socket.requests == [bundle[:136]]
            assert same_a[:232] == second[:232] == bundle[:232]
            assert same_a[:512] != second[:512]
            assert (out / "factory.bin").read_bytes()[0x20000:] == same_a
            assert len(same_a) == 512 + ((len(app) + 3) & ~3)
            assert len(second) == 512 + ((len(app_b) + 3) & ~3)
            assert len(bundle) == len(same_a) + len(second) - 512

    wrong = AgentSocket(ECDSAKey.generate(curve=ec.SECP384R1()))
    with (
        patch("paramiko.agent.get_agent_connection", return_value=wrong),
        closing(Agent()) as agent,
    ):
        try:
            sign_bundle(agent, pub, 8, 2, app, app_b)
        except RuntimeError as error:
            assert "Matching P-384" in str(error)
        else:
            raise AssertionError("unrelated agent identity accepted")
    assert not wrong.requests

    def fixture(version, security, a=app, b=app_b):
        socket = AgentSocket(key)
        with (
            patch("paramiko.agent.get_agent_connection", return_value=socket),
            closing(Agent()) as agent,
        ):
            result = sign_bundle(agent, pub, version, security, a, b)
        assert socket.requests == [result[:136]]
        return result

    full = fixture(
        9, 2, app.ljust(fw.MAX_BODY, b"\xff"), app_b.ljust(fw.MAX_BODY, b"\xff")
    )
    assert all(len(image) == 256 * 1024 for image in split_bundle(full, pub))
    first = split_bundle(fixture(7, 1), pub)[0]
    lower = split_bundle(fixture(1, 2), pub)[0]
    # A different signed build with identical version numbers must not splice in.
    edited = bytearray(same_a[512:])
    edited[100] ^= 1
    mixed = fixture(8, 2, bytes(edited), app_b)
    assert len(mixed) == len(bundle)
    alternate = fixture(8, 2, app + b"extra", app_b + b"test")
    alt_a, alt_b = split_bundle(alternate, pub)
    assert len(alt_a) != len(same_a) and len(alt_b) != len(second)
    for bad in (
        same_a + second,
        bundle[:-1],
        bundle + b"x",
        bundle[:512] + second[512:] + same_a[512:],
        bundle[:512] + mixed[512:],
        bundle[:-1] + bytes([bundle[-1] ^ 1]),
        b"NRFKEY03" + bundle[8:],
    ):
        try:
            split_bundle(bad, pub)
        except (ValueError, InvalidSignature):
            continue
        raise AssertionError("bundle accepted")
    boot = (images / "boot.bin").read_bytes()
    assert pub in boot
    Path("target/test-data/test-factory.bin").write_bytes(factory(boot, first, pub))
    Path("target/test-data/test-same.img").write_bytes(same_a)
    Path("target/test-data/test2.img").write_bytes(second)
    Path("target/test-data/test-lower.img").write_bytes(lower)
    with patch.object(fw, "verify_header", wraps=fw.verify_header) as check:
        assert fw.verify_bundle(bundle, pub) == ((8, 2), (same_a, second))
        check.assert_called_once()
    assert verify(second, pub) == (8, 2)
    for pos in (
        0,
        8,
        12,
        16,
        24,
        28,
        32,
        79,
        80,
        84,
        88,
        135,
        136,
        231,
        232,
        236,
        511,
        600,
    ):
        bad = bytearray(second)
        bad[pos] ^= 1
        try:
            verify(bytes(bad), pub)
        except (InvalidSignature, ValueError):
            continue
        raise AssertionError(pos)

    class Fake:
        def __init__(self):
            self.release_point = pub
            self.sent = []
            self.received = bytearray()
            self.done = False
            self.receipt = None

        def call(self, _, b, on_keepalive=None):
            self.sent.append(b)
            if b.startswith(b"\x43\x10"):
                for state in (
                    device.STATUS.UPNEEDED,
                    device.STATUS.PROCESSING,
                    device.STATUS.UPNEEDED,
                    device.STATUS.PROCESSING,
                ):
                    on_keepalive(state)
            if b.startswith((b"\x43\x10", b"\x43\x11")):
                self.receipt = bytes(range(16))
                return b"\0" + self.receipt
            if b.startswith(b"\x43\x03"):
                if b[2:] != self.receipt:
                    return b"\x27"
                self.receipt = None
                return b"\0"
            if b == b"\x43\x01":
                return b"\0" + self.release_point
            if b == b"\x43\0":
                return b"\0" + pack("<IIBB", 7, 1, int(b"\x43\x11SWD" in self.sent), 0)
            return b"\0"

        def close(self):
            pass

        def open_path(self, path):
            assert path == b"test"

        def write(self, r):
            assert len(r) == 65 and r[0] == 0
            assert int.from_bytes(r[5:9], "little") == len(self.received)
            if r[1] == 1:
                self.received.extend(r[9 : 9 + r[2]])
            else:
                assert r[1] == 2 and not r[2]
                self.done = True
            return len(r)

        def read(self, n, timeout):
            return pack("<II", 0, len(self.received)).ljust(n, b"\0")

    fake = Fake()
    with (
        patch.object(device, "normal", return_value=fake),
        patch.object(device.time, "sleep"),
        redirect_stdout(StringIO()),
    ):
        try:
            device.maintain(["lock"])
        except ValueError:
            pass
        assert fake.sent == [b"\x43\0"]
        device.maintain(["lock", "--confirm-erase-to-unlock"])
        assert fake.sent.count(b"\x43\x11SWD") == 1
        assert fake.receipt is None
    for code in (0x2D, 0x2F, 0xF3):
        with (
            patch.object(fake, "call", return_value=bytes([code])),
            redirect_stdout(StringIO()) as log,
        ):
            try:
                device.request_update(fake, second)
            except ValueError:
                assert "Update authorized" not in log.getvalue()
            else:
                raise AssertionError("Failed touch was accepted")
    # Drive the management CLI in both directions and inspect actual HID writes.
    package = Path("target/test-data/release.ab")
    package.write_bytes(bytes(fw.MAX_BUNDLE + 1))
    for size in [fw.MAX_BUNDLE + 1, 0]:
        with patch.object(
            Path, "stat", return_value=type("Stat", (), {"st_size": size})()
        ):
            try:
                fw.read_limited(package, fw.MAX_BUNDLE)
            except ValueError:
                pass
            else:
                raise AssertionError("oversize file accepted")
    package.write_bytes(full)
    assert fw.read_limited(package, fw.MAX_BUNDLE) == full
    package.write_bytes(bundle)
    for changed_key in [False, True]:
        before, after = Fake(), Fake()
        if changed_key:
            after.release_point = public_point(
                f"{wrong.key.get_name()} {wrong.key.get_base64()}".encode()
            )

        with (
            patch.object(device, "normal", side_effect=[before, after]),
            patch.object(device, "status", side_effect=[(7, 1, 0, 0), (8, 2, 0, 1)]),
            patch.object(device, "transfer"),
            patch.object(device.hid, "enumerate", return_value=[]),
            patch.object(device.time, "sleep"),
            redirect_stdout(StringIO()) as log,
        ):
            try:
                device.maintain(["update", str(package)])
            except ValueError as error:
                assert (
                    "Release key changed"
                    if changed_key
                    else "Maintenance receipt rejected"
                ) in str(error)
            else:
                raise AssertionError("replacement device accepted")
            assert "Confirmed" not in log.getvalue()
    for receipt in (b"", bytes(16), b"x"):
        fake = Fake()
        with (
            patch.object(device, "normal", return_value=fake),
            patch.object(device, "request_update", return_value=receipt),
            patch.object(device, "status", side_effect=[(7, 1, 0, 0), (8, 2, 0, 1)]),
            patch.object(device, "transfer") as transfer,
            patch.object(device.hid, "enumerate", return_value=[]),
            patch.object(device.time, "sleep"),
            redirect_stdout(StringIO()) as log,
        ):
            try:
                device.maintain(["update", str(package)])
            except ValueError as error:
                assert (
                    "Invalid maintenance receipt" if receipt else "identity unverified"
                ) in str(error)
            else:
                raise AssertionError("missing or malformed receipt accepted")
            assert transfer.called == (not receipt)
            assert "Confirmed" not in log.getvalue()
    for invalid in (
        b"",
        pub[:-1],
        bytes(97),
        b"\x04" + bytes(96),
        public_point(f"{wrong.key.get_name()} {wrong.key.get_base64()}".encode()),
    ):
        fake = Fake()
        fake.release_point = invalid
        with (
            patch.object(device, "normal", return_value=fake),
            redirect_stdout(StringIO()),
        ):
            try:
                device.maintain(["update", str(package)])
            except (ValueError, InvalidSignature):
                pass
            else:
                raise AssertionError("invalid device key accepted")
        assert fake.sent == [b"\x43\0", b"\x43\x01"]
    fake = Fake()
    with (
        patch.object(device, "normal", return_value=fake),
        patch.object(device, "status", return_value=(1, 3, 0, 0)),
        patch("builtins.input", side_effect=AssertionError("downgrade prompted")),
        redirect_stdout(StringIO()),
    ):
        try:
            device.maintain(["update", str(package)])
        except ValueError as error:
            assert "Security downgrade" in str(error)
        else:
            raise AssertionError("security downgrade accepted")
    assert fake.sent == [b"\x43\x01"]

    for answer in ("", "n", "invalid", EOFError(), KeyboardInterrupt()):
        fake = Fake()
        with (
            patch.object(device, "normal", return_value=fake),
            patch.object(device, "status", return_value=(9, 2, 0, 0)),
            patch("builtins.input", side_effect=[answer]),
            patch.object(device, "transfer") as transfer,
            redirect_stdout(StringIO()),
        ):
            try:
                device.maintain(["update", str(package)])
            except RuntimeError as error:
                assert "Update cancelled" in str(error)
            else:
                raise AssertionError("update proceeded without confirmation")
            transfer.assert_not_called()
        assert fake.sent == [b"\x43\x01"]

    for release, security, target in [
        (7, 1, 0),
        (9, 2, 1),
        (8, 2, 0),
        (8, 2, 1),
        (8, 1, 0),
        (9, 1, 1),
    ]:
        expected = (same_a, second)[target]
        fake = Fake()
        with (
            patch.object(device, "normal", return_value=fake),
            patch.object(
                device,
                "status",
                side_effect=[(release, security, 0, 1 - target), (8, 2, 0, target)],
            ),
            patch.object(device.time, "sleep"),
            patch.object(
                device.hid, "enumerate", side_effect=[[], [{"path": b"test"}]]
            ),
            patch.object(device.hid, "device", return_value=fake),
            patch("builtins.input", return_value="Y" if target else "yes") as prompt,
            redirect_stdout(StringIO()) as log,
        ):
            device.maintain(["update", str(package)])
        output = log.getvalue()
        if release >= 8:
            action = "Reinstall" if release == 8 else "Roll back"
            prompt.assert_called_once_with(f"{action} firmware? [y/N] ")
            assert f"Release {release} -> 8, security {security} -> 2" in output
            assert ("will be blocked" in output) == (security < 2)
        else:
            prompt.assert_not_called()
        assert output.count("Touch detected") == 2
        assert (
            output.index("Hold interrupted")
            < output.index("Release now. Update authorized")
            < output.index("Bootloader connected")
        )
        assert fake.sent == [
            b"\x43\x01",
            bytes([0x43, 0x10]) + sha384(expected[:512]).digest(),
            b"\x43\x01",
            b"\x43\x03" + bytes(range(16)),
        ]
        assert fake.done and bytes(fake.received) == expected
    print(
        f"One SSH signature per release. Bundle {len(bundle)} bytes, USB A {len(same_a)}, USB B {len(second)}."
    )
    print(
        "SSH agent signing, signed metadata, explicit lock switch and HID packetization passed"
    )
