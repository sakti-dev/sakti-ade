CREATE UNIQUE INDEX only_one_running ON plan_turns(status) WHERE status='running';
PRAGMA user_version=1;
