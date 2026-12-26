"""Check Host inspection APIs against disposable state and a real delivery over Iroh."""

import json
import os
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from cutover_fixture import HostProcess, clone_snapshot, create_snapshot, snapshot_unchanged
from plan_to_delivery import check_plan_to_delivery
from projects_parity import DB_FILE, RustHost, copy_store, envelope, iroh_host


def get(call, path, status=200):
    reply = call(json.dumps(envelope("GET", path)).encode())
    assert reply["status"] == status, (path, reply)
    return reply["body"]


def check_delivery(call, mission, proposal, graph, slices):
    mission_id = mission["mission_id"]
    prefix = f"/v1/missions/{mission_id}"
    page = get(call, "/v1/mission-proposals?limit=1")
    assert [row["proposal_id"] for row in page["proposals"]] == [proposal["proposal_id"]], page
    assert page["next_cursor"] is None, page
    board = get(call, "/v1/missions?view=board")
    card = next(row for row in board["cards"] if row["mission_id"] == mission_id)
    assert card["status"] == "done", card
    assert get(call, f"{prefix}/worker-blockers")["blockers"] == []
    integrations = get(call, f"{prefix}/worker-integrations")["integrations"]
    by_slice = {row["attempt"]["slice_id"]: row for row in integrations}
    assert sorted(by_slice) == sorted(row["slice"]["slice_id"] for row in slices), integrations

    for row in slices:
        slice_id = row["slice"]["slice_id"]
        attempt = row["slice"]["attempt_id"]
        attempts_path = f"{prefix}/work-slices/{slice_id}/attempts"
        history = get(call, f"{attempts_path}?limit=1")
        assert history["build_id"] == graph["build_id"], history
        assert history["current"]["attempt_id"] == attempt and history["current"]["integrated"], history
        detail = get(call, f"{attempts_path}/{attempt}")
        assert detail["attempt"] == history["current"], detail
        receipt = by_slice[slice_id]
        assert receipt["attempt"]["attempt_id"] == attempt and receipt["state"] == "integrated", receipt
        assert receipt["receipt"]["mission_commit"] == row["integrated_commit"], receipt
        get(call, f"{attempts_path}?limit=0", 400)
        get(call, f"{attempts_path}/12345678-1234-4123-8123-123456789abc", 404)


def check_rust_written(host, probe, library, root):
    snapshot = root / "source"
    manifest = create_snapshot(host, snapshot)
    rust_copy = clone_snapshot(snapshot, root / "reference")
    blood_copy = clone_snapshot(snapshot, root / "adopted")
    mission_id = manifest["ids"]["mission_id"]
    prefix = f"/v1/missions/{mission_id}"
    paths = {
        "/v1/missions?view=board": "cards",
        "/v1/mission-proposals": "proposals",
        f"{prefix}/worker-blockers": "blockers",
        f"{prefix}/worker-integrations": "integrations",
    }
    control = Path(rust_copy["root"]) / "control"
    with HostProcess(host, rust_copy["data_dir"], home=control / "home",
                     acp_bin=control / "vibe-acp") as rust:
        reference = {path: rust.get(path) for path in paths}
    database = Path(blood_copy["database"])
    env = {"SAKTI_BLOOD_PLAN_DB": str(database), "SAKTI_BLOOD_BUILD_DB": str(database)}
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        for path, key in paths.items():
            observed = get(call, path)[key]
            expected = reference[path][key]
            if key in ("cards", "proposals"):
                assert expected, path
            assert observed == expected, (path, observed, expected)
    snapshot_unchanged(snapshot)


def run(host, probe, library, root):
    config = root / "pi"
    config.mkdir()
    profile = config / "models.json"
    profile.write_text(json.dumps({"providers": {"fixture": {
        "api": "openai-completions",
        "baseUrl": "https://example.test/v1",
        "apiKey": "disposable-example-key",
        "models": [{"id": "simulated", "name": "Disposable model"}],
    }}}))
    profile.chmod(0o600)

    collections = ("/v1/missions", "/v1/missions?view=board", "/v1/mission-proposals")
    models_path = "/v1/worker-runtime-capabilities/pi/models"
    with patch.dict(os.environ, {"PI_CODING_AGENT_DIR": str(config)}):
        with RustHost(host, root / "baseline") as rust:
            baseline = {}
            for path in (*collections, models_path):
                status, body = rust.call(envelope("GET", path))
                assert status == 200, (path, status, body)
                baseline[path] = body
        assert baseline[models_path] == [{"model_id": "fixture/simulated", "name": "Disposable model"}]
        database = copy_store(root / "baseline", root / "empty") / DB_FILE
        env = {"SAKTI_BLOOD_PLAN_DB": str(database), "SAKTI_BLOOD_BUILD_DB": str(database)}
        with iroh_host(probe, library, database, plan_env=env) as (call, _):
            for path, expected in baseline.items():
                assert get(call, path) == expected, path
            profile.chmod(0o664)
            assert get(call, models_path) == []
            profile.chmod(0o600)
            moved_profile = config / "original-models.json"
            profile.rename(moved_profile)
            profile.symlink_to(moved_profile)
            assert get(call, models_path) == []
            profile.unlink()
            moved_profile.rename(profile)
            assert get(call, models_path) == baseline[models_path]
            capabilities_path = "/v1/worker-runtime-capabilities"
            providers = get(call, capabilities_path)["providers"]
            ids = [row["agent_id"] for row in providers]
            assert "mistral-vibe" in ids and ids == sorted(set(ids)), providers
            assert all(set(row) == {"agent_id", "ready", "modes", "blocker"} for row in providers)
    database = copy_store(root / "baseline", root / "delivery") / DB_FILE
    home = root / "home"
    home.mkdir()
    check_plan_to_delivery(probe, library, database, home, inspection=check_delivery)
    check_rust_written(host, probe, library, root)
    print("Host inspection Iroh passed: Rust parity, Pi model inventory, and persisted delivery views")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: host_inspection.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-host-inspection-") as directory:
        run(*(Path(arg).resolve() for arg in sys.argv[1:]), Path(directory))
