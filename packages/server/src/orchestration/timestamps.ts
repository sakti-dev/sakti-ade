/**
 * Parses a DB timestamp as UTC milliseconds.
 *
 * SQLite writes `YYYY-MM-DD HH:MM:SS` (no zone, no `T`), which `Date.parse`
 * reads as local time; every orchestration timestamp is written in UTC, so the
 * space form gets a `T` and a `Z` before parsing. A `T`-bearing value already
 * carries its own zone. Unparseable input is `0` ("epoch"), the same sentinel
 * the callers' age math treats as "long past due".
 */
export const parseIsoMs = (value: string): number => {
  const parsed = Date.parse(
    value.includes("T") ? value : `${value.replace(" ", "T")}Z`
  );
  return Number.isNaN(parsed) ? 0 : parsed;
};
