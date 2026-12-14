"""Offline classification contract. No Host, network, profile or credential."""
import os
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from host import Blocked, antigravity_policy
from roles import Case, google_slot, worker_blocker


def blocked(check, arg, reason):
    try:
        check(arg)
    except Blocked as failure:
        assert str(failure) == reason
    else:
        raise AssertionError("unexpected admission")


with tempfile.TemporaryDirectory() as directory:
    os.environ["SAKTI_NATIVE_SETTINGS_ROOT"] = str(Path(directory).resolve())
    case = Case(["antigravity", "full_access", "1.5.29", "1.5.29"], "entry")
    blocked(google_slot, case, "antigravity_google_slot_missing")

mode = dict(mode="full_access", enforcement="native_with_host_bridge",
            restart_on_change=True, pending_action_resume="no_pending_action")
antigravity_policy(dict(modes=[mode], blocker=None))
for modes in ([], [mode, mode], [dict(mode, enforcement="native")]):
    blocked(antigravity_policy, dict(modes=modes, blocker=None), "antigravity_policy_unsupported")

for label in ("antigravity_model_unavailable", "antigravity_thought_level_unavailable"):
    assert worker_blocker("antigravity", "not_dispatched", "unsupported_configuration", [label]) == label
    for state in ("unknown", "dispatched"):
        assert worker_blocker("antigravity", state, "unsupported_configuration", [label]) == "unsupported_configuration"
assert worker_blocker("antigravity", "not_dispatched", "policy_unsupported", []) == "antigravity_policy_unsupported"
assert worker_blocker("codex", "dispatched", "protocol_error", []) == "protocol_error"
