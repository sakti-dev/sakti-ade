import type { Client } from "@libsql/client";
import { schema } from "./schema.ts";

export type Window = { maximum: number; milliseconds: number };
type Permit = { allowed: true } | { allowed: false; retryAt: number };
export type Snapshot<T> = { value: T; storedAt: number; freshUntil: number };
export const sourceIndexKey = "source-index:v1";

export class Store {
  private readonly db: Client;

  constructor(db: Client) {
    this.db = db;
  }

  async migrate() {
    await this.db.batch(schema, "write");
  }

  async enroll(id: string, digest: string, now: number) {
    await this.db.execute({
      sql: "INSERT INTO installations (id, token_digest, created_at) VALUES (?, ?, ?)",
      args: [id, digest, now],
    });
  }

  async authenticate(digest: string) {
    const { rows } = await this.db.execute({
      sql: "SELECT id FROM installations WHERE token_digest = ? AND revoked_at IS NULL",
      args: [digest],
    });
    return rows[0] ? String(rows[0].id) : null;
  }

  // Admission and the conditional insert run in one write transaction.
  async reserve(scope: string, window: Window, now: number): Promise<Permit> {
    const [insert, retry] = await this.db.batch([
      {
        sql: `INSERT INTO permits (scope, expires_at)
              SELECT ?, ?
              WHERE (SELECT count(*) FROM permits WHERE scope = ? AND expires_at > ?) < ?
                AND NOT EXISTS (
                  SELECT 1 FROM upstream_delays WHERE scope = ? AND until_at > ?
                )
              RETURNING id`,
        args: [scope, now + window.milliseconds, scope, now, window.maximum, scope, now],
      },
      {
        sql: `SELECT max(
                 coalesce((SELECT min(expires_at) FROM permits WHERE scope = ? AND expires_at > ?), ?),
                 coalesce((SELECT until_at FROM upstream_delays WHERE scope = ?), ?)
               ) AS retry_at`,
        args: [scope, now, now + 1000, scope, now],
      },
      {
        sql: "DELETE FROM permits WHERE id IN (SELECT id FROM permits WHERE expires_at <= ? LIMIT 100)",
        args: [now],
      },
    ], "write");
    if (insert.rows.length) return { allowed: true };
    return { allowed: false, retryAt: Number(retry.rows[0].retry_at) };
  }

  async delay(scope: string, until: number) {
    await this.db.execute({
      sql: `INSERT INTO upstream_delays (scope, until_at) VALUES (?, ?)
            ON CONFLICT(scope) DO UPDATE SET until_at = max(until_at, excluded.until_at)`,
      args: [scope, until],
    });
  }

  async read<T>(key: string): Promise<Snapshot<T> | null> {
    const { rows } = await this.db.execute({
      sql: "SELECT payload, stored_at, fresh_until FROM catalog_cache WHERE key = ?",
      args: [key],
    });
    const row = rows[0];
    return row ? {
      value: JSON.parse(String(row.payload)),
      storedAt: Number(row.stored_at),
      freshUntil: Number(row.fresh_until),
    } : null;
  }

  async claim(key: string, holder: string, now: number, leaseTime: number) {
    const [result] = await this.db.batch([
      {
        sql: `INSERT INTO refresh_leases (key, holder, expires_at) VALUES (?, ?, ?)
              ON CONFLICT(key) DO UPDATE
              SET holder = excluded.holder, expires_at = excluded.expires_at
              WHERE refresh_leases.expires_at <= ?
              RETURNING key`,
        args: [key, holder, now + leaseTime, now],
      },
      { sql: "DELETE FROM refresh_leases WHERE expires_at <= ?", args: [now] },
    ], "write");
    return result.rows.length > 0;
  }

  async publish<T>(key: string, holder: string, value: T, now: number, ttl: number) {
    const staleRetention = 7 * 24 * 60 * 60 * 1000;
    const [result] = await this.db.batch([
      {
        sql: `INSERT INTO catalog_cache (key, payload, stored_at, fresh_until)
            SELECT ?, ?, ?, ?
            WHERE EXISTS (
              SELECT 1 FROM refresh_leases WHERE key = ? AND holder = ? AND expires_at > ?
            )
            ON CONFLICT(key) DO UPDATE
            SET payload = excluded.payload, stored_at = excluded.stored_at, fresh_until = excluded.fresh_until
            RETURNING key`,
        args: [key, JSON.stringify(value), now, now + ttl, key, holder, now],
      },
      {
        sql: `DELETE FROM catalog_cache WHERE key IN (
                SELECT key FROM catalog_cache WHERE stored_at <= ? AND key <> ? LIMIT 100
              )`,
        args: [now - staleRetention, sourceIndexKey],
      },
    ], "write");
    return result.rows.length > 0;
  }

  async release(key: string, holder: string) {
    await this.db.execute({
      sql: "DELETE FROM refresh_leases WHERE key = ? AND holder = ?",
      args: [key, holder],
    });
  }
}
