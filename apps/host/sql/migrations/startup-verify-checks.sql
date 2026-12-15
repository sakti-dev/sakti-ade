CREATE TABLE IF NOT EXISTS verify_check_receipts (
    run_id TEXT PRIMARY KEY REFERENCES verify_runs(run_id),
    receipt_json TEXT NOT NULL
);
