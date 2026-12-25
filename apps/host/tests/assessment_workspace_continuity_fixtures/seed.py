"""Seed only isolated test state into an already migrated disposable Host database."""
import json
from pathlib import Path
import runpy
import sqlite3
import sys
import uuid

root = Path(sys.argv[1])
assert root.name == "data" and root.parent.name.startswith("sakti-e2e-")
kind = sys.argv[2]
uid = lambda: str(uuid.uuid4())
sel = json.dumps({"profile_id": None, "configuration": {"agent_id": "pi", "model":"fixture/a", "options":{}}}, separators=(",", ":"))
db = sqlite3.connect(root/"host.sqlite3")
db.execute("pragma foreign_keys=on")
if kind == "merge":
    fixture = Path(__file__).resolve().parents[2]/"src/missions/merge/tests/fixtures/git.py"
    review = runpy.run_path(str(fixture))["seed"](root, "different", existing=True)["passed_review"]
    db.execute("update mission_approvals set selection_json=? where mission_id=?", (sel,review["build"]["mission_id"]))
    mid=review["build"]["mission_id"]
    content={"markdown":"Review both Projects","projects":[]}
    spec={"mission_id":mid,"revision":1,"origin":"user","source_turn_id":None,"content":content}
    db.execute("insert into specify_revisions values(?,1,'user',NULL,?)",(mid,json.dumps(content)))
    db.execute("insert into specify_approvals values(?,1)",[mid])
    db.execute("update build_authorizations set specification=? where build_id=?",(json.dumps(spec),review["build"]["build_id"]))
    print(json.dumps(review))
else:
    mid,bid,pid,worker = [uid() for _ in range(4)]
    sha="a"*40
    rootpath=root.parent/"example"
    rootpath.mkdir()
    common=rootpath/".git"
    common.mkdir()
    db.execute("insert into projects values(?,?,?,?)",(pid,"API",str(rootpath),str(common)))
    db.execute("insert into mission_proposals values(NULL,?,?,1)",(mid,mid))
    db.execute("insert into mission_revisions values(?,1,'{}','[]')",[mid])
    db.execute("insert into mission_approvals values(NULL,?,?,1,?,'{}',?)",(mid,mid,uid(),sel))
    member={"project_id":pid,"name":"API","base_branch":"refs/heads/main","base_commit":sha}
    db.execute("insert into mission_members values(?,0,?,?)",(mid,pid,json.dumps(member)))
    db.execute("insert into mission_delivery_gate values(?,1,1,?)",(mid,bid))
    content={"markdown":"Approved API checks","projects":[]}
    spec={"mission_id":mid,"revision":1,"origin":"user","source_turn_id":None,"content":content}
    db.execute("insert into specify_revisions values(?,1,'user',NULL,?)",(mid,json.dumps(content)))
    db.execute("insert into specify_approvals values(?,1)",[mid])
    db.execute("insert into build_authorizations(build_id,mission_id,revision,specification,state,error) values(?,?,1,?,'ready',NULL)", (bid,mid,json.dumps(spec)))
    loc={"root":str(rootpath),"common":str(common),"root_id":"1:2","common_id":"1:3"}
    db.execute("insert into build_members values(?,?,'refs/heads/main',?,?,?,'dir','/fixture/mission','ready',NULL)",
               (bid,pid,sha,"sakti/m/"+mid+"/"+pid,json.dumps(loc)))
    item={"id":"api","title":"API check","objective":"Check API","project_id":pid,"depends_on":[]}
    db.execute("insert into slice_generations values(?,?,'ready',NULL,?)",(bid,uid(),json.dumps({"slices":[item]})))
    branch="sakti/w/"+mid+"/"+worker
    db.execute("insert into slice_attempts values(?,'api',?,?,?,?,'/fixture/worker','dir','prepared',NULL)",(bid,pid,worker,sha,branch))
    db.execute("insert into lifecycle_state(build_id,phase,round,version) values(?,'build',1,1)",[bid])
    db.execute("insert into worker_modes values(?,'ask_for_approval')",[bid])
    db.execute("insert into lifecycle_worker_attempts values(?,?,'api',?,?,?,'/fixture/worker','dir','failed',3,'ask_for_approval','protocol_error')",(worker,bid,pid,sha,branch))
    db.execute("insert into lifecycle_current_workers values(?,'api',?,?)",(bid,pid,worker))
    db.execute("insert into worker_control(attempt_id,selection_json,safe) values(?,?,0)",(worker,sel))
    db.execute("insert into worker_runs values(?,?,2,'dispatched',1,321,'protocol_error','check failed')",(uid(),worker))
    print(json.dumps({"mission":mid,"worker":worker,"build":bid}))
db.commit()
assert not db.execute("pragma foreign_key_check").fetchall()
