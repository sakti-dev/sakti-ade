-- Only durable inputs of snapshot::current; no lifecycle service is being tested here.
CREATE TABLE verify_runs(seq INTEGER PRIMARY KEY, run_id TEXT,review_id TEXT,kind TEXT,state TEXT);
CREATE TABLE verify_reviewer_bindings(run_id TEXT,selection_json TEXT);
CREATE TABLE lifecycle_reviews(review_id TEXT,build_id TEXT,round INTEGER,verdict_json TEXT);
CREATE TABLE lifecycle_state(review_id TEXT,build_id TEXT,round INTEGER,phase TEXT,blocker TEXT,resume_required INTEGER);
CREATE TABLE build_authorizations(build_id TEXT,mission_id TEXT,revision INTEGER,state TEXT);
CREATE TABLE mission_delivery_gate(mission_id TEXT,build_id TEXT,spec_revision INTEGER,approved_revision INTEGER);
CREATE TABLE specify_approvals(mission_id TEXT,revision INTEGER);
INSERT INTO build_authorizations VALUES('build','mission',1,'ready');
INSERT INTO mission_delivery_gate VALUES('mission','build',1,1);
INSERT INTO specify_approvals VALUES('mission',1);
