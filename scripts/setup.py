"""Prepare OpenSK and the Rust cross-compilation tools."""

import os
from pathlib import Path
from shutil import which
from subprocess import run

ROOT = Path(__file__).resolve().parents[1]
CHECKOUT = Path("third_party/OpenSK")


def main():
    os.chdir(ROOT)
    revision = Path("third_party/opensk.rev").read_text().strip()
    git = ["git", "-C", str(CHECKOUT)]
    if not CHECKOUT.exists():
        run(["git", "init", CHECKOUT], check=True)
        run(
            [*git, "remote", "add", "origin", "https://github.com/google/OpenSK.git"],
            check=True,
        )
    head = run(
        [*git, "rev-parse", "--verify", "HEAD"],
        text=True,
        capture_output=True,
        check=False,
    )
    if head.returncode and (CHECKOUT / ".git").is_dir():
        run([*git, "fetch", "--depth", "1", "origin", revision], check=True)
        run([*git, "checkout", "--detach", "FETCH_HEAD"], check=True)
    elif head.stdout.strip() != revision:
        raise SystemExit(
            "Unexpected OpenSK revision. Preserve local edits and check third_party/opensk.rev."
        )

    run(["rustup", "target", "add", "thumbv7em-none-eabihf"], check=True)
    run(["rustup", "component", "add", "llvm-tools-preview"], check=True)
    if not all(which(name) for name in ("rust-objcopy", "rust-size")):
        run(["cargo", "install", "cargo-binutils", "--locked"], check=True)


if __name__ == "__main__":
    main()
