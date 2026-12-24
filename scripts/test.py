"""Run offline tests with temporary keys and the native Rust host target."""

import os
import sys
from pathlib import Path
from subprocess import check_output, run

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools.fw import public_point


def main():
    os.chdir(ROOT)
    run([sys.executable, "-m", "tests.test_host"], check=True)
    version = check_output(["rustc", "-vV"], text=True)
    host = next(
        line.split()[1] for line in version.splitlines() if line.startswith("host:")
    )
    pub = public_point(Path("target/test-data/images/dev.pub").read_bytes())
    env = dict(os.environ, NRFKEY_PUBLIC_HEX=pub.hex())
    run(
        [
            "cargo",
            "run",
            "--locked",
            "--manifest-path",
            "tests/sim/Cargo.toml",
            "--target-dir",
            "target/sim",
            "--release",
            "--target",
            host,
        ],
        env=env,
        check=True,
    )


if __name__ == "__main__":
    main()
