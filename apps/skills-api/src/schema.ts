export const schema = [
  `CREATE TABLE IF NOT EXISTS installations (
    id TEXT PRIMARY KEY,
    token_digest TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
  )`,
  `CREATE TABLE IF NOT EXISTS permits (
    id INTEGER PRIMARY KEY,
    scope TEXT NOT NULL,
    expires_at INTEGER NOT NULL
  )`,
  "CREATE INDEX IF NOT EXISTS permits_scope_expiry ON permits(scope, expires_at)",
  "CREATE INDEX IF NOT EXISTS permits_expiry ON permits(expires_at)",
  `CREATE TABLE IF NOT EXISTS catalog_cache (
    key TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    stored_at INTEGER NOT NULL,
    fresh_until INTEGER NOT NULL
  )`,
  "CREATE INDEX IF NOT EXISTS catalog_cache_stored ON catalog_cache(stored_at)",
  `CREATE TABLE IF NOT EXISTS refresh_leases (
    key TEXT PRIMARY KEY,
    holder TEXT NOT NULL,
    expires_at INTEGER NOT NULL
  )`,
  "CREATE INDEX IF NOT EXISTS refresh_leases_expiry ON refresh_leases(expires_at)",
  `CREATE TABLE IF NOT EXISTS upstream_delays (
    scope TEXT PRIMARY KEY,
    until_at INTEGER NOT NULL
  )`,
];
