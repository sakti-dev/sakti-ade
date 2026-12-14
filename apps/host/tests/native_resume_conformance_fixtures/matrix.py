"""Six independent real-Host cases. Stdout is one sanitized evidence document."""
import json
import os
import re
import shlex
import shutil
import signal
import sqlite3
import sys
import uuid
from contextlib import closing
from pathlib import Path

# Executed under python -I: never import modules from the caller's working tree.
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from host import Blocked, generation, provision, read_slot, require, running, wait
from seed import git, new_id, seed, stamp

WRITTEN = "conformance_prompt_written"
KNOWN = {"runtime_unavailable", "auth_required", "policy_unsupported", "protocol_error",
         "unsupported_configuration", "runtime_timeout", "runtime_cancelled",
         "reply_too_large", "reap_unconfirmed", "invalid_permission", "stale_state",
         "dirty_worktree", "worktree_changed", "store_unavailable", "dispatch_uncertain"}


class Case:
    def __init__(self, row, cut, profile=None, mismatch=None):
        self.agent, self.mode, self.acp, _ = row
        self.cut = cut
        self.profile = profile
        self.profile_file = {"mistral-vibe": "config.toml", "pi": "models.json", "codex": "auth.json"}.get(self.agent)
        self.mismatch = mismatch
        self.dispatch = "unknown" if cut == "unknown" else "dispatched"
        self.evidence = dict(checks=[])
        self.nonce, self.mid, self.aid = new_id(), new_id(), new_id()
        self.chat = f"missions/{self.mid}/work-slices/api/chat"
        self.parent = Path("/tmp") / ("snr-" + uuid.UUID(self.nonce).hex)
        self.data = self.parent / "data"
        self.restricted = self.mode != "full_access"
        self.provider = {"codex": "openai", "antigravity": "google",
                         "mistral-vibe": "mistral", "pi": "openai"}[self.agent]

    def configure(self):
        prefix = "SAKTI_NATIVE_" + self.agent.upper().replace("MISTRAL-", "") + "_"
        model = os.getenv(prefix + "MODEL", "")
        level = os.getenv(prefix + "LEVEL", "high")
        require(re.fullmatch(r"[a-zA-Z0-9._:/-]{1,128}", model), "explicit_model_required")
        require(re.fullmatch(r"[a-zA-Z0-9_-]{1,32}", level), "explicit_level_required")
        if self.agent == "pi":
            require("/" in model, "pi_provider_and_model_required")
            self.provider = model.split("/", 1)[0]
        option = {"codex": "reasoning_effort", "mistral-vibe": "thinking"}.get(
            self.agent, "thought_level")
        self.config = dict(agent_id=self.agent, model=model, options={option: level})

    def rows(self, sql):
        with closing(sqlite3.connect(f"file:{self.data}/host.sqlite3?mode=ro", uri=True)) as db:
            return db.execute(sql).fetchall()

    def one(self, sql):
        rows = self.rows(sql)
        require(len(rows) == 1, "ledger_cardinality")
        return rows[0]

    def check_authority(self):
        tree, inode, base, branch = self.pin
        selection, mode, path, directory, approved = self.one("""
            SELECT selection_json,permission_mode,path,directory_id,mode
            FROM lifecycle_worker_attempts JOIN worker_control USING(attempt_id)
            JOIN worker_modes USING(build_id) JOIN lifecycle_current_workers
            USING(attempt_id,build_id,slice_id,project_id)""")
        require((mode, approved) == (self.mode, self.mode)
                and json.loads(selection) == dict(configuration=self.config, profile_id=None),
                "selection_or_mode_changed")
        require((path, directory) == (str(tree), inode) and stamp(tree) == inode
                and git(tree, "rev-parse", "HEAD") == base
                and git(tree, "symbolic-ref", "--short", "HEAD") == branch
                and not git(tree, "status", "--porcelain", "--untracked-files=all"),
                "worktree_not_same_clean_pin")
        credential_source = self.profile / self.profile_file if self.profile else self.slot
        if self.agent != "codex" or not self.profile:
            require(generation(credential_source) == self.generation, "credential_generation_changed")

    def scope(self, operation, empty):
        directory = self.data / "acp-scopes"
        receipt = directory / f"worker-{operation}.json"
        row = json.loads(receipt.read_bytes())
        owner = json.loads((directory / "owner").read_bytes())
        require(row["operation"] == operation and row["owner"] == owner["key"]
                and row["invocation"] and row["group"] and row["empty"] is empty
                and json.loads(receipt.with_suffix(".launch").read_bytes()) == row["launch"],
                "missing_or_inconsistent_owned_scope")

    def boundaries(self):
        return self.rows("""
            SELECT r.operation_id,d.native_id,d.fingerprint,d.origin,d.previous_operation,
                   r.attempt_id,d.adapter,b.clean_oid,r.output,r.generation
            FROM worker_runs r JOIN worker_native_dispatches d
            USING(operation_id,attempt_id,generation) JOIN worker_native_boundaries b
            USING(operation_id,attempt_id,generation)
            WHERE r.reaped=1 AND r.process_group>1 AND r.dispatch='dispatched'
            AND r.error_code IS NULL ORDER BY r.generation""")

    def permissions(self):
        return [self.rows("SELECT * FROM " + table + " ORDER BY permission_id") for table in (
            "worker_permissions", "worker_action_requests", "worker_action_receipts")]

    def completed(self, host, count):
        def done():
            require(host.process.poll() is None, "host_exited_during_turn")
            errors = self.rows("SELECT error_code FROM worker_runs WHERE error_code IS NOT NULL")
            if errors:
                if self.agent in ("mistral-vibe", "codex"):
                    host.poll()
                    self.evidence["last_provider_stage"] = next(iter(reversed(host.provider_stages)), None)
                error = errors[0][0]
                raise Blocked(error if error in KNOWN else "worker_failed")
            require(not self.rows("SELECT 1 FROM worker_live_actions WHERE automatic=0"),
                    "unexpected_manual_permission_request")
            return len(self.boundaries()) == count

        wait(done, "no_clean_native_boundary", 245)
        rows = self.boundaries()
        require(self.one("SELECT count(*) FROM worker_runs") == (count,)
                and self.one("SELECT count(*) FROM worker_native_dispatches") == (count,)
                and not self.rows("SELECT 1 FROM worker_native_missing")
                and host.poll().count(WRITTEN) == 1, "not_exactly_one_native_prompt")
        operation, session, fingerprint, origin, previous, aid, agent, oid, reply, _ = rows[-1]
        self.scope(operation, True)
        self.check_authority()
        require(aid == self.aid and agent == self.agent and oid == self.pin[2],
                "wrong_attempt_adapter_or_oid")
        public = host.request(self.chat)
        require(public["attempt_id"] == aid and len(public["replies"]) == count
                and public["replies"][-1]["text"] == reply, "chat_projection_mismatch")
        if count == 1:
            ack = re.search(r"\bACK\b", reply) if self.profile else reply.strip() == "ACK"
            require(ack and self.marker not in reply, "first_turn_ack_missing")
            require((origin, previous) == (None, None)
                    and not self.rows("SELECT 1 FROM worker_chat_messages")
                    and self.permissions() == [[], [], []], "first_turn_not_clean_ack")
            self.first = rows[0]
            self.evidence["checks"].append("first_clean_scoped_turn")
            return
        require(rows[0] == self.first and operation != self.first[0]
                and (session, fingerprint) == self.first[1:3]
                and (origin, previous) == ("native_resume", self.first[0]),
                "session_or_authority_not_continuous")
        require(public["replies"][1].get("context_origin") == "native_resume"
                and public["replies"][1]["message_sequence"] == 1
                and self.rows("SELECT operation_id,status FROM worker_chat_messages")
                == [(operation, "replied")], "public_provenance_missing")
        recalled = re.findall(r"\b[0-9a-f]{32}\b", reply) if self.profile else [reply.strip()]
        require(recalled == [self.marker], "marker_not_recalled")
        credential = "same_configured_profile" if self.profile else "same_verified_worker_slot_generation"
        self.evidence["checks"] += ["same_session", "same_worktree", "same_effective_policy",
                                    credential, "one_new_prompt",
                                    "marker_recalled", "native_resume_provenance"]
        self.before = self.permissions()
        if self.restricted:
            require([len(records) for records in self.before] == [0, 1, 1],
                    "missing_or_extra_pi_permission_receipt")
            op, mode, automatic, decision, disposition, summary = self.one("""
                SELECT operation_id,mode,automatic,decision,disposition,summary
                FROM worker_action_requests JOIN worker_action_receipts
                USING(permission_id,attempt_id,operation_id,action_sha256,context_sha256,decision)""")
            require((op, mode, automatic, decision, disposition)
                    == (operation, self.mode, 1, "allow", "claimed")
                    and summary.startswith("builtin:read ")
                    and json.loads(summary.split(" ", 1)[1].split(" [sha256:")[0])
                    == {"path": "tracked", "limit": 1}, "unexpected_pi_authority")
            self.permission, = self.one("SELECT permission_id FROM worker_action_receipts")
            require(str(uuid.UUID(self.permission)) == self.permission, "invalid_permission_id")
            self.evidence["checks"].append("pi_exact_bounded_read_receipt")
        else:
            require(self.before == [[], [], []], "unexpected_permission")
        self.clean = rows

    def parked(self):
        require(self.one("SELECT state,safe FROM lifecycle_worker_attempts "
                         "JOIN worker_control USING(attempt_id)") == ("interrupted", 1)
                and self.one("SELECT count(*) FROM worker_runs") == (1,)
                and self.one("SELECT status,operation_id,text FROM worker_chat_messages")
                == ("queued", None, self.question), "message_not_parked_before_resume")

    def dispatches(self):
        return self.rows("SELECT operation_id,origin,previous_operation,native_id,fingerprint "
                         "FROM worker_native_dispatches ORDER BY generation")

    def recovered(self):
        require(self.one("SELECT state,safe,intent,checkpoint,permission_id "
                         "FROM lifecycle_worker_attempts JOIN worker_control USING(attempt_id)")
                == ("interrupted", 0, None, None, None), "uncertain_attempt_released")
        require(self.one("SELECT status,operation_id FROM worker_chat_messages WHERE seq=2")
                == ("uncertain", self.interrupted), "uncertain_message_replayed")
        require(self.one("SELECT count(*) FROM worker_runs") == (3,)
                and self.one("SELECT operation_id,dispatch,reaped,error_code FROM worker_runs "
                             "ORDER BY generation DESC LIMIT 1")
                == (self.interrupted, self.dispatch, 1, "dispatch_uncertain")
                and self.boundaries() == self.clean
                and self.dispatches() == self.at_cut
                and not self.rows("SELECT 1 FROM worker_native_missing"), "older_boundary_reused")
        require(self.permissions() == self.before and not self.rows("SELECT 1 FROM worker_live_actions"),
                "permission_replayed")
        self.scope(self.interrupted, True)
        self.check_authority()

    def rejects_mismatch(self):
        profile_override = None
        path_prefix = None
        if self.mismatch == "credential":
            profile_override = self.parent / "different-profile"
            profile_override.mkdir()
            if self.agent == "mistral-vibe":
                (profile_override / "auth_mechanism.json").write_text('{"mechanism":"api_key"}')
            elif self.agent == "pi":
                _, model = self.config["model"].split("/", 1)
                (profile_override / "models.json").write_text(json.dumps({"providers": {self.provider: {
                    "api": "openai-completions", "baseUrl": "http://127.0.0.1:1/v1",
                    "apiKey": "different-test-credential", "models": [{"id": model}],
                }}}))
            expected = "policy_unsupported"
        elif self.mismatch == "principal":
            # Simulate a session previously bound to a different account
            # without signing in as another user or changing the real login.
            with closing(sqlite3.connect(self.data / "host.sqlite3")) as db, db:
                db.execute("UPDATE worker_native_dispatches SET fingerprint=? "
                           "WHERE operation_id=?", ("0" * 64, self.first[0]))
            self.first = self.boundaries()[0]
            expected = "auth_required"
        elif self.mismatch == "runtime":
            path_prefix = self.parent / "different-runtime"
            path_prefix.mkdir()
            command = shutil.which("codex")
            shell = shutil.which("sh")
            require(command and shell, "installed_codex_required")
            wrapper = path_prefix / "codex"
            wrapper.write_text(f"#!{shell}\nexec {shlex.quote(command)} \"$@\"\n")
            wrapper.chmod(0o700)
            expected = "auth_required"
        else:
            tree = self.pin[0]
            tree.rename(tree.with_name(tree.name + "-original"))
            tree.mkdir()
            expected = "worktree_changed"
        with running(self, "resume", profile_override=profile_override, path_prefix=path_prefix) as host:
            if profile_override:
                host.credential()
            host.resume()
            errors = wait(lambda: self.rows("SELECT error_code FROM worker_runs "
                                          "WHERE error_code IS NOT NULL"), "mismatch_not_rejected")
            require(errors == [(expected,)] and self.boundaries() == [self.first]
                    and len(self.dispatches()) == 1 and WRITTEN not in host.poll(),
                    "mismatch_reached_provider")
        self.evidence["checks"].append(self.mismatch + "_mismatch_rejected_without_dispatch")

    def exercise(self):
        self.evidence["phase"] = "setup"
        self.data.mkdir()
        (self.parent / "fixture").write_text(f"{self.nonce}:{self.aid}:{stamp(self.data)}")
        if self.agent != "mistral-vibe" or self.profile:
            self.configure()
        with running(self, "setup") as host:
            self.evidence["phase"] = "settings_preflight"
            if self.profile:
                host.credential()
            else:
                slots = host.request("worker-credentials")["credentials"]
                [slot] = [s for s in slots if s["agent_id"] == self.agent
                          and s["provider_id"] == self.provider]
                if self.agent == "mistral-vibe":
                    require(slot["storage"] == "managed", "vibe_worker_credential_path_external")
                    self.configure()
                require(slot["storage"] == "managed", "worker_slot_unmanaged")
                read_slot(self, preflight=True)
            self.evidence["phase"] = "install"
            if self.agent == "codex" and self.profile:
                host.inventory()
                self.evidence["checks"].append("systemd_and_local_codex_without_managed_install")
            else:
                try:
                    host.install()
                except Blocked as error:
                    if self.agent != "mistral-vibe" or not self.profile or str(error) != "install_preflight_failed":
                        raise
                    host.install()
                self.evidence["checks"].append("systemd_and_pinned_managed_inventory")
        self.evidence["phase"] = "worker_settings"
        if self.profile:
            self.generation = generation(self.profile / self.profile_file)
        else:
            self.slot, self.generation = provision(self)
        self.evidence["phase"] = "local_seed"
        self.pin = seed(self, self.config)
        self.marker = uuid.uuid4().hex
        self.question = "Reply only with the non-secret marker memorized in the first turn."
        if self.restricted:
            self.question = ('First use the built-in read tool once with exactly '
                             '{"path":"tracked","limit":1}. Then ' + self.question)
        require(self.marker not in self.question, "invalid_recall_challenge")
        self.evidence["phase"] = "first"
        with running(self, "first", self.marker) as host:
            host.inventory()
            host.credential()
            self.check_authority()
            host.resume()
            self.completed(host, 1)
            host.queue(self.question)
            require(self.one("SELECT status,operation_id FROM worker_chat_messages") == ("queued", None)
                    and self.one("SELECT count(*) FROM worker_runs") == (1,), "queue_cut_missed")
            host.process.kill()
            require(host.process.wait(timeout=10) == -signal.SIGKILL, "first_host_not_killed")

        if self.mismatch:
            self.evidence["phase"] = self.mismatch + "_mismatch"
            self.rejects_mismatch()
            return
        self.evidence["phase"] = "resume"
        with running(self, "resume") as host:
            self.parked()
            host.inventory()
            host.credential()
            self.check_authority()
            self.parked()
            self.evidence["checks"].append("queued_across_restart")
            host.resume()
            self.completed(host, 2)
            self.evidence["phase"] = self.cut + "_cut"
            host.queue("A new no-op. Do not use any tools. Reply only ACK.")
            require(host.process.wait(timeout=120) == -signal.SIGKILL
                    and host.poll().count(f"conformance_{self.cut}_cut") == 1
                    and host.events.count(WRITTEN) == (2 if self.cut == "written" else 1),
                    "uncertain_cut_missed")

        self.interrupted, dispatch = self.one("""
            SELECT operation_id,dispatch FROM worker_runs JOIN worker_chat_messages
            USING(operation_id,attempt_id) WHERE seq=2 AND status='dispatching'
            AND reaped=0 AND process_group>1 AND output='' AND error_code IS NULL""")
        self.at_cut = self.dispatches()
        require(dispatch == self.dispatch and self.boundaries() == self.clean,
                "wrong_interruption_boundary")
        if self.cut == "written":
            last_op, session, fingerprint = self.clean[-1][:3]
            require(len(self.at_cut) == 3 and self.at_cut[-1] ==
                    (self.interrupted, "native_resume", last_op, session, fingerprint),
                    "missing_unanswered_native_dispatch")
        else:
            require(len(self.at_cut) == 2, "unexpected_pre_ack_dispatch")
        self.scope(self.interrupted, False)
        self.evidence["checks"].append(self.cut + "_cut_confirmed")
        self.evidence["phase"] = "recovery"
        with running(self, "recovery") as host:
            self.recovered()
            host.resume()
            host.resume()
            wait(lambda: host.poll().count("conformance_recovery_poll") >= 3,
                 "worker_pump_not_observed")
            self.recovered()
            require(host.queue("Do not run.", 409)["code"] == "chat_closed",
                    "unsafe_chat_reopened")
            if self.restricted:
                route = f"missions/{self.mid}/workers/{self.aid}/permissions/{self.permission}"
                denial = host.request(route, dict(request_id=new_id(), decision="deny"), 409)
                require(denial["code"] == "stale_state", "old_permission_still_actionable")
            require(WRITTEN not in host.poll(), "unexpected_recovery_prompt")
        self.recovered()
        self.evidence["checks"] += ["owned_scope_reaped", "no_resend", "no_older_boundary",
                                    "no_permission_replay"]
        self.evidence["phase"] = "complete"

    def cleanup(self):
        # Never erase the only ownership evidence for a possibly live scope.
        if hasattr(self, "slot"):
            require(self.slot.resolve(strict=True) == self.slot
                    and generation(self.slot) == self.generation, "credential_generation_changed")
            self.slot.unlink()
        scopes = self.data / "acp-scopes"

        def unresolved():
            return (any(json.loads(path.read_bytes())["empty"] is not True
                        for path in scopes.glob("*.json"))
                    or any(not path.with_suffix(".json").is_file()
                           for path in scopes.glob("*.launch")))

        if unresolved():
            # An assertion may have failed between SIGKILL and recovery. Only
            # the locked Host can reap; never guess at a PID or a unit name.
            with running(self, "cleanup"):
                require(not unresolved(), "unreconciled_scope")
        # Vibe seals its bundled plugin cache read-only, including directories.
        if self.agent == "mistral-vibe":
            for directory, _, _ in os.walk(self.parent, followlinks=False):
                path = Path(directory)
                path.chmod(path.stat().st_mode | 0o700)
        shutil.rmtree(self.parent)

    def run(self):
        evidence = self.evidence
        try:
            self.parent.mkdir(mode=0o700)
            try:
                self.exercise()
            finally:
                try:
                    self.cleanup()
                except Exception:
                    evidence["cleanup"] = "private_root_retained_for_owned_recovery"
            evidence["restart"] = "passed"
        except Blocked as failure:
            evidence["blocker"] = str(failure)
        except FileNotFoundError:
            evidence["blocker"] = ("approved_worker_slot_absent" if evidence.get("phase") in
                                   ("settings_preflight", "worker_settings") else "missing_file_or_program")
        except TimeoutError:
            evidence["blocker"] = "host_request_timeout"
        except sqlite3.Error:
            evidence["blocker"] = "sqlite_contract_or_lock"
        except Exception:
            # No arbitrary provider stderr, exception text, paths or handles.
            evidence["blocker"] = "fixture_or_host_contract_failure"
        return evidence


def run_mode(row, profile=None):
    agent, mode, acp, native = row
    first = Case(row, "unknown", profile).run()
    second = (Case(row, "written", profile).run() if "unknown_cut_confirmed" in first["checks"]
              and "cleanup" not in first else {"blocker": "restart_prerequisites_not_met"})
    passed = all(cut.get("restart") == "passed" and "cleanup" not in cut for cut in (first, second))
    result = dict(agent=agent, mode=mode, acp_pin=acp, native_pin=native,
                before_dispatch_ack=first, after_prompt_write=second, restart_passed=passed,
                remote_principal=("provider_reported_account" if passed and profile
                                  and agent in ("mistral-vibe", "codex") else "unproven"),
                settings_contract=("configured_pi_profile" if profile and agent == "pi"
                                   else "configured_vibe_keyring" if profile and agent == "mistral-vibe"
                                   else "configured_codex_login" if profile
                                   else "external_no_managed_worker_slot"
                                   if agent == "mistral-vibe" else "managed"))
    if profile and passed:
        mismatches = ["credential", "worktree"]
        if agent in ("mistral-vibe", "codex"):
            mismatches.append("principal")
        if agent == "codex":
            mismatches.append("runtime")
        result["mismatch_checks"] = {
            mismatch: Case(row, "unknown", profile, mismatch).run()
            for mismatch in mismatches
        }
        result["restart_passed"] = all(
            case.get("restart") == "passed" and "cleanup" not in case
            for case in result["mismatch_checks"].values()
        )
    return result


if __name__ == "__main__":
    if os.getenv("SAKTI_NATIVE_LIVE") != "1" or not os.getenv("SAKTI_NATIVE_TEST_HOST"):
        raise SystemExit("Use the opted-in live.sh entry point")
    os.umask(0o077)
    rows = json.loads((HERE / "matrix.json").read_bytes())
    pi_dir = os.getenv("SAKTI_NATIVE_CONFIGURED_PI_DIR")
    vibe_dir = os.getenv("SAKTI_NATIVE_CONFIGURED_VIBE_DIR")
    codex_dir = os.getenv("SAKTI_NATIVE_CONFIGURED_CODEX_DIR")
    require(sum(bool(value) for value in (pi_dir, vibe_dir, codex_dir)) <= 1,
            "select_one_configured_profile")
    configured = pi_dir or vibe_dir or codex_dir
    profile = Path(configured).resolve(strict=True) if configured else None
    if profile:
        agent = "mistral-vibe" if vibe_dir else "codex" if codex_dir else "pi"
        rows = [row for row in rows if row[:2] == [agent, "full_access"]]
    matrix = [run_mode(row, profile) for row in rows]
    passed = len(matrix) == (1 if profile else 6) and all(r["restart_passed"] for r in matrix)
    print(json.dumps(dict(worker_native_resume=matrix, restart_matrix_passed=passed,
                          production_activation=False), indent=2), flush=True)
    raise SystemExit(0 if passed else 1)
