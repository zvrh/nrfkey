"""Offline tests. Test signatures must never use a deployed trust root."""

import tomllib
from contextlib import chdir, closing
from pathlib import Path
from shutil import copytree
from struct import pack
from tempfile import TemporaryDirectory
from unittest.mock import patch

from cryptography.hazmat.primitives import serialization as ser
from cryptography.hazmat.primitives.asymmetric import ec
from paramiko import Agent, ECDSAKey, Message

from scripts import build
from tools import fw
from tools.fw import public_point


class AgentSocket:
    """Exercise Paramiko's real agent framing without contacting a user agent."""

    def __init__(self, key):
        self.key = key
        self.identities = [(key, "NrfKey firmware signing")]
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
            assert len(header) == fw.SIGNED and msg.get_int() == 0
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
    name = "NrfKey firmware signing"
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

    root = Path("target/test-data")
    images = root / "images"

    def config(version, security, app, boot):
        return {
            "version": f"0.0.{version}",
            "metadata": {
                "firmware": {
                    "security-version": security,
                    "app-version": app,
                    "boot-version": boot,
                }
            },
        }

    def fixture(version, security, app, boot):
        socket = AgentSocket(key)
        with (
            patch("paramiko.agent.get_agent_connection", return_value=socket),
            closing(Agent()) as agent,
        ):
            result = fw.sign_release(
                agent,
                pub,
                config(version, security, app, boot),
                *((images / f"{n}.bin").read_bytes() for n in ("app", "app-b", "boot")),
            )
        assert socket.requests == [result[1][0][: fw.SIGNED]]
        return result

    _, (first, _, initial) = fixture(7, 1, 1, 1)
    (root / "test-factory.bin").write_bytes(
        fw.factory((images / "stage0.bin").read_bytes(), initial, first)
    )
    bundle, (same_a, second, boot) = fixture(8, 2, 2, 2)
    for filename, data in {
        "test-same.img": same_a,
        "test2.img": second,
        "update.boot": boot,
        "update.zip": bundle,
        "test-lower.img": fixture(1, 2, 2, 2)[1][0],
        "boot-only.zip": fixture(8, 1, 1, 2)[0],
        "app-only.zip": fixture(8, 1, 2, 1)[0],
        "cyan.zip": fixture(9, 2, 3, 4)[0],
    }.items():
        (root / filename).write_bytes(data)
    cargo = Path("Cargo.toml").read_bytes()
    version = tomllib.loads(cargo.decode())["package"]["version"]
    images = images.resolve()
    with (
        TemporaryDirectory() as temp,
        chdir(temp),
        patch.object(build, "ROOT", Path.cwd()),
        patch.object(build, "compile_images", lambda work, pub: copytree(images, work)),
        patch("sys.argv", ["build.py", "--key-name", name]),
        patch("paramiko.agent.get_agent_connection", return_value=AgentSocket(key)),
    ):
        Path("Cargo.toml").write_bytes(cargo)
        build.main()
        assert sorted(x.name for x in Path("dist").iterdir()) == [
            f"nrfkey-{version}-factory.bin",
            f"nrfkey-{version}.zip",
        ]
