#!/usr/bin/env node
/**
 * Stage the pinned `codedb` release binary for the Electron package.
 *
 * `electron-builder.yml` copies `resources/bin/${platform}-${arch}` to
 * `Resources/bin` inside the app, which is the read-only bundle
 * `packages/server/src/codedb/codedb-bundle.ts` seeds `~/.sakti/tools/bin`
 * from on first launch. The pin (tag + per-asset SHA-256) lives in
 * `packages/server/src/codedb/codedb-manifest.json`, so packaging and the
 * runtime updater can never disagree about the release.
 *
 * The download is verified twice: against the release's `checksums.sha256`
 * and against the digest pinned in the manifest. A staged binary that already
 * matches the pin is reused, so re-packaging costs nothing.
 *
 * `SKIP_CODEDB_FETCH=1` keeps whatever is staged (offline builds);
 * `--platform=` / `--arch=` override the host target.
 */

import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const REPO_ROOT = path.resolve(import.meta.dirname, "../../..");
const MANIFEST_PATH = path.join(
  REPO_ROOT,
  "packages/server/src/codedb/codedb-manifest.json"
);
const STAGING_ROOT = path.join(REPO_ROOT, "apps/desktop/resources/bin");
const RELEASES = "https://github.com/justrach/codedb/releases/download";
const CHECKSUMS_ASSET = "checksums.sha256";
const USER_AGENT = "sakti-code-codedb-packager";
const MAX_ASSET_BYTES = 256 * 1024 * 1024;
const HEX_DIGEST_PATTERN = /^[\da-f]{64}$/u;

/** Release asset per `<platform>-<arch>`, matching the runtime mapping. */
const ASSETS = {
  "darwin-arm64": "codedb-darwin-arm64",
  "darwin-x64": "codedb-darwin-x86_64",
  "linux-arm64": "codedb-linux-arm64",
  "linux-x64": "codedb-linux-x86_64",
  "win32-x64": "codedb-windows-x86_64.exe",
};

const fail = (message) => {
  throw new Error(`[codedb] ${message}`);
};

/** `--name=value` flags; anything else is ignored. */
const flags = () => {
  const parsed = new Map();
  for (const argument of process.argv.slice(2)) {
    const separator = argument.indexOf("=");
    if (separator <= 0) {
      continue;
    }
    parsed.set(argument.slice(0, separator), argument.slice(separator + 1));
  }
  return parsed;
};

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

const fetchBytes = async (url) => {
  const response = await fetch(url, {
    headers: { "user-agent": USER_AGENT },
    redirect: "follow",
  });
  if (!response.ok) {
    fail(`download failed: ${response.status} ${url}`);
  }
  return new Uint8Array(await response.arrayBuffer());
};

/** SHA-256 the release lists for `asset`, or `null` when it lists none. */
const listedChecksum = (checksums, asset) => {
  for (const line of checksums.split("\n")) {
    const [digest, file] = line.trim().split(/\s+/u);
    if (digest === undefined || file === undefined) {
      continue;
    }
    if (file.replace(/^\*/u, "") !== asset) {
      continue;
    }
    const lowered = digest.toLowerCase();
    if (HEX_DIGEST_PATTERN.test(lowered)) {
      return lowered;
    }
  }
  return null;
};

const main = async () => {
  if (process.env["SKIP_CODEDB_FETCH"] === "1") {
    console.log(
      "[codedb] SKIP_CODEDB_FETCH=1: keeping the staged binary as is"
    );
    return;
  }
  const parsedFlags = flags();
  const platform =
    parsedFlags.get("--platform") ??
    process.env["CODEDB_PLATFORM"] ??
    process.platform;
  const arch =
    parsedFlags.get("--arch") ?? process.env["CODEDB_ARCH"] ?? process.arch;
  const target = `${platform}-${arch}`;
  const asset = ASSETS[target];
  if (asset === undefined) {
    fail(`no codedb build for ${target}`);
  }
  const manifest = JSON.parse(fs.readFileSync(MANIFEST_PATH, "utf-8"));
  const pinned = manifest.checksums[asset]?.toLowerCase();
  if (pinned === undefined) {
    fail(`the manifest pins no checksum for ${asset}`);
  }
  const binaryName = platform === "win32" ? "codedb.exe" : "codedb";
  const targetDir = path.join(STAGING_ROOT, target);
  const targetPath = path.join(targetDir, binaryName);

  if (
    fs.existsSync(targetPath) &&
    sha256(fs.readFileSync(targetPath)) === pinned
  ) {
    console.log(`[codedb] ${target} is already staged (${manifest.tag})`);
    return;
  }

  const listed = listedChecksum(
    new TextDecoder().decode(
      await fetchBytes(`${RELEASES}/${manifest.tag}/${CHECKSUMS_ASSET}`)
    ),
    asset
  );
  if (listed === null) {
    fail(`codedb ${manifest.tag} publishes no checksum for ${asset}`);
  }
  if (listed !== pinned) {
    fail(
      `codedb ${manifest.tag} publishes ${listed} for ${asset}, but the manifest pins ${pinned}`
    );
  }

  const bytes = await fetchBytes(`${RELEASES}/${manifest.tag}/${asset}`);
  if (bytes.byteLength > MAX_ASSET_BYTES) {
    fail(`${asset} is too large to be a codedb build`);
  }
  const digest = sha256(bytes);
  if (digest !== pinned) {
    fail(`${asset} failed its checksum: expected ${pinned}, got ${digest}`);
  }

  fs.mkdirSync(targetDir, { recursive: true });
  const stagedPath = path.join(targetDir, `.${binaryName}.${process.pid}.tmp`);
  try {
    fs.writeFileSync(stagedPath, bytes, { mode: 0o755 });
    fs.renameSync(stagedPath, targetPath);
  } catch (error) {
    fs.rmSync(stagedPath, { force: true });
    throw error;
  }
  const megabytes = (bytes.byteLength / (1024 * 1024)).toFixed(1);
  console.log(
    `[codedb] staged ${asset} (${manifest.tag}, ${megabytes} MB) at apps/desktop/resources/bin/${target}/${binaryName}`
  );
};

await main();
