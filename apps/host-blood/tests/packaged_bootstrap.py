"""Exercise fresh and adopted databases through the packaged Blood Host."""

import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from plan_to_delivery import check_plan_to_delivery
from projects_parity import DB_FILE, RustHost, envelope, make_checkout, sqlite_snapshot


def delivery(package, database, home, *, adopted_project=None):
    database.parent.mkdir(parents=True, exist_ok=True)
    home.mkdir()
    check_plan_to_delivery(
        package / "bin" / "sakti-iroh-spike",
        package / "lib" / "libhost_blood.so",
        database,
        home,
        packaged=package / "bin" / "sakti-host-blood",
        adopted_project=adopted_project,
    )


def run(package, rust_binary, root, previous_rust=None):
    fresh = root / "fresh" / DB_FILE
    assert not fresh.exists()
    delivery(package, fresh, root / "fresh-home")
    assert fresh.is_file()
    print("Packaged bootstrap passed: empty DB, exclusive lock, Done, stable Iroh ID and cursor replay")

    rust_home = root / "rust-home"
    rust_home.mkdir()
    repo = make_checkout(rust_home, root / "rust-project", "retained project")
    original = root / "rust-original"
    snapshot_host = previous_rust or rust_binary
    with RustHost(snapshot_host, original) as rust:
        status, project = rust.call(envelope("POST", "/v1/projects", {"path": str(repo)}))
        assert status == 201, (status, project)
        contender = subprocess.run(
            [package / "bin" / "sakti-host-blood", "--data-dir", original],
            capture_output=True, text=True, timeout=10,
        )
        assert contender.returncode != 0 and "exclusively lock" in contender.stderr, contender
    adopted = sqlite_snapshot(original / DB_FILE, root / "adopted" / DB_FILE)
    delivery(package, adopted, root / "adopted-home", adopted_project=project["project_id"])
    # Restore the pre-cutover backup into a separate data directory. The Rust
    # and Blood background services do not share Mission execution state.
    restored = sqlite_snapshot(original / DB_FILE, root / "restored" / DB_FILE)
    with RustHost(snapshot_host, restored.parent) as rollback:
        status, projects = rollback.call(envelope("GET", "/v1/projects"))
        assert status == 200 and projects["projects"] == [project], projects
    with RustHost(rust_binary, restored.parent) as rust:
        status, projects = rust.call(envelope("GET", "/v1/projects"))
        assert status == 200 and projects["projects"] == [project], projects
    print("Packaged adoption passed: snapshot retained Project, reached Done, and restored backup reopened in Rust")


if __name__ == "__main__":
    if len(sys.argv) not in (3, 4):
        raise SystemExit("usage: packaged_bootstrap.py NIX_PACKAGE RUST_HOST_BINARY [PREVIOUS_RUST_HOST_BINARY]")
    package, rust, *previous = (Path(argument).resolve() for argument in sys.argv[1:])
    with TemporaryDirectory(prefix="sakti-packaged-bootstrap-") as directory:
        run(package, rust, Path(directory), previous[0] if previous else None)
