import { createClient } from "@libsql/client/web";
import { Store } from "./store.ts";

export function required(name: string) {
  const value = process.env[name];
  if (!value?.trim()) throw new Error(name + " is required");
  return value;
}

export function connect() {
  const url = required("TURSO_DATABASE_URL");
  if (!["libsql:", "https:"].includes(new URL(url).protocol)) {
    throw new Error("TURSO_DATABASE_URL must use libsql or HTTPS");
  }
  return createClient({ url, authToken: required("TURSO_AUTH_TOKEN") });
}

export async function migrate() {
  const db = connect();
  try {
    await new Store(db).migrate();
  } finally {
    db.close();
  }
}
