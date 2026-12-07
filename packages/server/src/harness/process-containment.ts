/**
 * Descendant process containment for ACP harness subprocesses.
 *
 * Every harness is spawned as its own process-group leader
 * (`detached: process.platform !== "win32"` — Windows keeps `detached: false`
 * so stdio pipes through `.cmd` shims stay intact) with
 * `forceKillAfter: "5 seconds"`, which makes Effect's Node spawner SIGTERM the
 * whole process group when the connection scope closes and SIGKILL it after
 * the grace period.
 *
 * On Linux with a writable cgroup v2 hierarchy we additionally lease a
 * per-connection cgroup and move the harness into it before `exec` (via a
 * tiny `/bin/sh` wrapper), so teardown can `cgroup.kill` every descendant —
 * including double-forked daemons that escaped the process group. When cgroup
 * v2 delegation is unavailable (containers, non-systemd hosts) we fall back to
 * a POSIX process-group kill (`process.kill(-pid, ...)`) plus a `/proc` PID
 * sweep. Windows tears the tree down with `taskkill /PID <pid> /T /F`.
 */
import { execFile } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

import { Effect, Redacted, Scope } from "effect";
import { ChildProcess } from "effect/process";

/** Grace period between the group SIGTERM and the hard kill on teardown. */
const POSIX_TERM_GRACE_MS = 1000;
/** How long to wait for a leased cgroup to drain after `cgroup.kill`. */
const CGROUP_DRAIN_TIMEOUT_MS = 5000;
const CGROUP_DRAIN_POLL_MS = 10;
/** Lease directories are named `sakti-acp-<ownerPid>-<random>`. */
const CGROUP_LEASE_PREFIX = "sakti-acp-";

export interface LinuxCgroupLease {
  readonly path: string;
  readonly relativePath: string;
  readonly exists: () => boolean;
  readonly kill: () => void;
  readonly populated: () => boolean;
  readonly remove: () => void;
}

export interface ProcessContainment {
  /**
   * The command to spawn: the original command with containment spawn
   * options merged in, plus the cgroup wrapper on Linux when a lease was
   * acquired.
   */
  readonly command: ChildProcess.Command;
  /** Records the spawned leader pid so the finalizer can tear the tree down. */
  readonly setPid: (pid: number) => void;
  /**
   * Registers the tree-teardown finalizer on the connection scope. Register
   * right after spawning: scope finalizers run LIFO, so this runs *before*
   * the spawner's own release and can still walk `/proc` while the leader is
   * alive (orphans are reparented once it exits).
   */
  readonly addFinalizer: (scope: Scope.Scope) => Effect.Effect<void, never>;
  /** Best-effort cleanup when the spawn itself failed (no pid was set). */
  readonly dispose: () => void;
}

/** Spawn options that make every ACP subprocess a killable process tree. */
const withContainmentSpawnOptions = (
  command: ChildProcess.Command
): ChildProcess.Command =>
  command._tag === "StandardCommand"
    ? ChildProcess.make(command.command, [...command.args], {
        ...command.options,
        detached: process.platform !== "win32",
        forceKillAfter: "5 seconds",
      })
    : command;

const decodeMountInfoPath = (value: string): string =>
  value.replaceAll(/\\[0-7]{3}/gu, (match) =>
    String.fromCodePoint(Number.parseInt(match.slice(1), 8))
  );

const parseUnifiedCgroupPath = (contents: string): string | undefined => {
  const matches = [...contents.matchAll(/^0::(?<path>\/.*)$/gmu)];
  return matches.length === 1 ? matches[0]?.groups?.path : undefined;
};

const isSafeCgroupPath = (value: string): boolean =>
  value.startsWith("/") &&
  !value.includes("(deleted)") &&
  path.posix.normalize(value) === value;

interface Cgroup2Mount {
  readonly mountPoint: string;
  readonly root: string;
}

const parseCgroup2Mounts = (contents: string): readonly Cgroup2Mount[] => {
  const mounts: Cgroup2Mount[] = [];
  for (const line of contents.split("\n")) {
    const [mount, filesystem] = line.split(" - ");
    if (mount === undefined || filesystem?.split(" ")[0] !== "cgroup2") {
      continue;
    }
    const fields = mount.split(" ");
    const { 3: root, 4: mountPoint } = fields;
    if (mountPoint === undefined || root === undefined) {
      continue;
    }
    mounts.push({
      mountPoint: decodeMountInfoPath(mountPoint),
      root: decodeMountInfoPath(root),
    });
  }
  return mounts;
};

const envValue = (value: string | Redacted.Redacted | undefined): string => {
  if (value === undefined) {
    return "";
  }
  return typeof value === "string" ? value : Redacted.value(value);
};

/** True when this process may create sub-cgroups in its own cgroup v2 subtree. */
export const linuxCgroupV2Available = (): boolean =>
  tryAcquireLinuxCgroupLease() !== undefined;

const isProcessAlive = (pid: number): boolean => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException | undefined)?.code !== "ESRCH";
  }
};

const readCgroupPopulated = (cgroupPath: string): boolean | undefined => {
  try {
    const events = fs.readFileSync(
      path.join(cgroupPath, "cgroup.events"),
      "utf-8"
    );
    const match = /(?:^|\n)populated (?<state>[01])(?:\n|$)/u.exec(events);
    const state = match?.groups?.state;
    if (state === "1") {
      return true;
    }
    if (state === "0") {
      return false;
    }
    return undefined;
  } catch {
    return undefined;
  }
};

/** Removes lease directories owned by dead processes that already drained. */
const sweepStaleCgroupLeases = (parentPath: string): void => {
  try {
    for (const entry of fs.readdirSync(parentPath, { withFileTypes: true })) {
      if (!entry.isDirectory() || !entry.name.startsWith(CGROUP_LEASE_PREFIX)) {
        continue;
      }
      const ownerPid = Number(
        entry.name.slice(CGROUP_LEASE_PREFIX.length).split("-")[0]
      );
      if (
        !Number.isSafeInteger(ownerPid) ||
        ownerPid <= 1 ||
        ownerPid === process.pid
      ) {
        continue;
      }
      if (isProcessAlive(ownerPid)) {
        continue;
      }
      const siblingPath = path.join(parentPath, entry.name);
      if (readCgroupPopulated(siblingPath) !== false) {
        continue;
      }
      try {
        fs.rmdirSync(siblingPath);
      } catch {
        // Not empty or already removed: the next sweep retries.
      }
    }
  } catch {
    // Parent cgroup unreadable: nothing to sweep.
  }
};

const tryCreateLinuxCgroupLease = (
  currentRelative: string,
  mount: Cgroup2Mount
): LinuxCgroupLease | undefined => {
  if (
    !isSafeCgroupPath(mount.root) ||
    !isSafeCgroupPath(mount.mountPoint) ||
    !(
      mount.root === "/" ||
      currentRelative === mount.root ||
      currentRelative.startsWith(`${mount.root}/`)
    )
  ) {
    return undefined;
  }
  const mountRelative =
    mount.root === "/"
      ? currentRelative
      : currentRelative.slice(mount.root.length);
  const currentPath = path.resolve(mount.mountPoint, `.${mountRelative}`);
  const resolvedMount = path.resolve(mount.mountPoint);
  if (
    currentPath !== resolvedMount &&
    !currentPath.startsWith(`${resolvedMount}${path.sep}`)
  ) {
    return undefined;
  }
  sweepStaleCgroupLeases(currentPath);
  const childName = `${CGROUP_LEASE_PREFIX}${process.pid}-${crypto.randomUUID().replaceAll("-", "")}`;
  const childPath = path.join(currentPath, childName);
  const childRelative = path.posix.join(currentRelative, childName);
  if (path.dirname(childPath) !== currentPath) {
    return undefined;
  }
  try {
    fs.mkdirSync(childPath, { mode: 0o700 });
    fs.accessSync(path.join(childPath, "cgroup.procs"), fs.constants.W_OK);
    fs.accessSync(path.join(childPath, "cgroup.kill"), fs.constants.W_OK);
    fs.accessSync(path.join(childPath, "cgroup.events"), fs.constants.R_OK);
    if (
      fs.readFileSync(path.join(childPath, "cgroup.type"), "utf-8").trim() !==
      "domain"
    ) {
      throw new Error("lease cgroup is not a domain cgroup");
    }
  } catch {
    try {
      fs.rmdirSync(childPath);
    } catch {
      // Already gone.
    }
    return undefined;
  }
  return {
    path: childPath,
    relativePath: childRelative,
    exists: () => fs.existsSync(childPath),
    kill: () => {
      fs.writeFileSync(path.join(childPath, "cgroup.kill"), "1\n");
    },
    populated: () => {
      const populated = readCgroupPopulated(childPath);
      if (populated === undefined) {
        throw new Error("lease cgroup.events has no populated state");
      }
      return populated;
    },
    remove: () => {
      const directories = (dir: string): string[] =>
        fs
          .readdirSync(dir, { withFileTypes: true })
          .flatMap((entry) =>
            entry.isDirectory()
              ? [
                  ...directories(path.join(dir, entry.name)),
                  path.join(dir, entry.name),
                ]
              : []
          );
      for (const directory of directories(childPath)) {
        fs.rmdirSync(directory);
      }
      fs.rmdirSync(childPath);
    },
  };
};

/**
 * Leases a per-connection cgroup v2 directory under the current cgroup, or
 * returns `undefined` when cgroup v2 delegation is unavailable (containers,
 * non-systemd hosts, non-Linux platforms).
 */
export const tryAcquireLinuxCgroupLease = (): LinuxCgroupLease | undefined => {
  if (process.platform !== "linux") {
    return undefined;
  }
  try {
    const currentRelative = parseUnifiedCgroupPath(
      fs.readFileSync("/proc/self/cgroup", "utf-8")
    );
    const mounts = parseCgroup2Mounts(
      fs.readFileSync("/proc/self/mountinfo", "utf-8")
    );
    if (currentRelative === undefined || !currentRelative.startsWith("/")) {
      return undefined;
    }
    if (!isSafeCgroupPath(currentRelative)) {
      return undefined;
    }
    for (const mount of mounts) {
      const lease = tryCreateLinuxCgroupLease(currentRelative, mount);
      if (lease !== undefined) {
        return lease;
      }
    }
    return undefined;
  } catch {
    return undefined;
  }
};

/** Resolves a possibly bare command name to an absolute executable path. */
const resolveExecutable = (
  command: string,
  cwd: string,
  env:
    | Readonly<Record<string, string | Redacted.Redacted | undefined>>
    | undefined
): string | undefined => {
  const pathEnv = envValue(env?.["PATH"]) || "/usr/bin:/bin";
  const candidates = command.includes(path.sep)
    ? [path.resolve(cwd, command)]
    : pathEnv.split(path.delimiter).map((entry) => {
        if (entry.length === 0) {
          return path.join(cwd, command);
        }
        const base = path.isAbsolute(entry) ? entry : path.resolve(cwd, entry);
        return path.join(base, command);
      });
  for (const candidate of candidates) {
    try {
      if (!fs.statSync(candidate).isFile()) {
        continue;
      }
      fs.accessSync(candidate, fs.constants.X_OK);
      return candidate;
    } catch {
      // Try the next candidate.
    }
  }
  return undefined;
};

/**
 * `/bin/sh` script that moves itself into the lease cgroup (before spawning
 * any children, so the whole tree lands in the lease) and then `exec`s the
 * real harness, keeping stdio pipes and the pid unchanged.
 */
const CGROUP_WRAPPER_SCRIPT = `lease_path=$1; expected=$2; shift 2
printf '%s\\n' "$$" > "$lease_path/cgroup.procs" || exit 125
actual=
while IFS= read -r line; do
  case "$line" in 0::*) [ -z "$actual" ] || exit 126; actual=\${line#0::};; esac
done < /proc/self/cgroup || exit 125
[ "$actual" = "$expected" ] || exit 126
trap 'exit 125' 0
[ -f "$1" ] && [ -x "$1" ] || { printf "%s: %s: not an executable file\\n" "$0" "$1" >&2; exit 125; }
exec "$@"`;

const wrapCommandForLinuxCgroupLease = (
  lease: LinuxCgroupLease,
  command: ChildProcess.Command
): ChildProcess.Command => {
  if (command._tag !== "StandardCommand") {
    return command;
  }
  const resolved = resolveExecutable(
    command.command,
    command.options.cwd ?? process.cwd(),
    command.options.env
  );
  if (resolved === undefined) {
    // Unresolvable command: spawn unwrapped and let the spawner report it.
    return command;
  }
  return ChildProcess.make(
    "/bin/sh",
    [
      "-c",
      CGROUP_WRAPPER_SCRIPT,
      "sakti-acp-cgroup",
      lease.path,
      lease.relativePath,
      resolved,
      ...command.args,
    ],
    { ...command.options }
  );
};

const readPpid = (pid: number): number | undefined => {
  try {
    const stat = fs.readFileSync(`/proc/${pid}/stat`, "utf-8");
    const closeParen = stat.lastIndexOf(")");
    if (closeParen === -1) {
      return undefined;
    }
    const ppid = Number(stat.slice(closeParen + 2).split(" ")[1]);
    return Number.isSafeInteger(ppid) ? ppid : undefined;
  } catch {
    return undefined;
  }
};

/** All living descendants of `rootPid`, found by walking `/proc` ppid links. */
export const listDescendantPids = (rootPid: number): readonly number[] => {
  if (process.platform === "win32") {
    return [];
  }
  let entries: string[];
  try {
    entries = fs.readdirSync("/proc");
  } catch {
    return [];
  }
  const ppidByPid = new Map<number, number>();
  for (const entry of entries) {
    if (!/^\d+$/u.test(entry)) {
      continue;
    }
    const ppid = readPpid(Number(entry));
    if (ppid !== undefined) {
      ppidByPid.set(Number(entry), ppid);
    }
  }
  const descendants: number[] = [];
  const queue: number[] = [rootPid];
  while (queue.length > 0) {
    const current = queue.shift() as number;
    for (const [pid, ppid] of ppidByPid.entries()) {
      if (ppid === current) {
        descendants.push(pid);
        queue.push(pid);
      }
    }
  }
  return descendants;
};

/** Signals one process; ESRCH (already gone) is ignored. */
const signalPid = (
  targetPid: number,
  signal: NodeJS.Signals
): Effect.Effect<void> =>
  Effect.suspend(() => {
    try {
      process.kill(targetPid, signal);
    } catch {
      // ESRCH: already gone.
    }
    return Effect.void;
  });

/** Signals the whole process group led by `pid` (POSIX detached children). */
const signalProcessGroup = (
  pid: number,
  signal: NodeJS.Signals
): Effect.Effect<void> => signalPid(-pid, signal);

/** Windows tree teardown: `taskkill /PID <pid> /T /F` kills the whole tree. */
const taskkillTree = (pid: number): Effect.Effect<void> =>
  Effect.callback((resume) => {
    execFile("taskkill", ["/PID", String(pid), "/T", "/F"], () =>
      resume(Effect.void)
    );
  });

/** POSIX fallback when no cgroup lease is available: group kill + PID sweep. */
const terminatePosixProcessTree = (
  pid: number,
  descendants: readonly number[]
): Effect.Effect<void> =>
  Effect.gen(function* () {
    yield* signalProcessGroup(pid, "SIGTERM");
    for (const descendant of descendants) {
      yield* signalPid(descendant, "SIGTERM");
    }
    yield* Effect.sleep(POSIX_TERM_GRACE_MS);
    for (const descendant of [...descendants, ...listDescendantPids(pid)]) {
      yield* signalPid(descendant, "SIGKILL");
    }
    yield* signalProcessGroup(pid, "SIGKILL");
  });

/** `cgroup.kill` the lease, wait for it to drain, sweep leftovers, remove it. */
const terminateLinuxCgroupLease = (
  lease: LinuxCgroupLease,
  pid: number,
  descendants: readonly number[]
): Effect.Effect<void> =>
  Effect.gen(function* () {
    const deadline = Date.now() + CGROUP_DRAIN_TIMEOUT_MS;
    while (lease.exists() && Date.now() < deadline) {
      try {
        lease.kill();
      } catch {
        // ENOENT: the cgroup is already gone.
      }
      let populated = true;
      try {
        populated = lease.populated();
      } catch {
        populated = false;
      }
      if (!populated) {
        break;
      }
      yield* Effect.sleep(CGROUP_DRAIN_POLL_MS);
    }
    // Backstop for anything that left the cgroup before the kill landed.
    for (const descendant of [...descendants, ...listDescendantPids(pid)]) {
      yield* signalPid(descendant, "SIGKILL");
    }
    yield* signalProcessGroup(pid, "SIGKILL");
    try {
      lease.remove();
    } catch {
      // EBUSY/ENOTEMPTY: a straggler is still draining; the next lease sweep
      // removes the directory once it empties.
    }
  });

const removeLeaseQuietly = (lease: LinuxCgroupLease | undefined): void => {
  if (lease === undefined) {
    return;
  }
  try {
    lease.remove();
  } catch {
    // Already gone or still draining; the stale-lease sweep retries later.
  }
};

const teardown = (
  getPid: () => number | undefined,
  lease: LinuxCgroupLease | undefined
): Effect.Effect<void> =>
  Effect.gen(function* () {
    const pid = getPid();
    if (process.platform === "win32") {
      if (pid === undefined) {
        removeLeaseQuietly(lease);
      } else {
        yield* taskkillTree(pid);
      }
      return;
    }
    if (pid === undefined) {
      // Spawn failed before a pid existed: drop the empty lease.
      removeLeaseQuietly(lease);
      return;
    }
    // Capture the descendant set while the leader is still alive: once it
    // exits, orphans are reparented to init and a ppid walk would miss them.
    const descendants = listDescendantPids(pid);
    if (lease !== undefined) {
      yield* terminateLinuxCgroupLease(lease, pid, descendants);
      return;
    }
    yield* terminatePosixProcessTree(pid, descendants);
  });

/**
 * Prepares containment for one harness command: leases a Linux cgroup v2
 * directory when possible (wrapping the command so the harness moves itself
 * into the lease before `exec`), and merges the detached/force-kill spawn
 * options. `addFinalizer` must be called on the connection scope before
 * spawning; `setPid` right after.
 */
export const makeProcessContainment = (
  command: ChildProcess.Command
): ProcessContainment => {
  const lease = tryAcquireLinuxCgroupLease();
  const wrapped =
    lease === undefined
      ? command
      : wrapCommandForLinuxCgroupLease(lease, command);
  const containedCommand = withContainmentSpawnOptions(wrapped);
  let pid: number | undefined;
  return {
    command: containedCommand,
    setPid: (value) => {
      pid = value;
    },
    addFinalizer: (scope) =>
      Scope.addFinalizer(
        scope,
        Effect.uninterruptible(teardown(() => pid, lease)).pipe(Effect.ignore)
      ),
    dispose: () => {
      if (pid === undefined) {
        removeLeaseQuietly(lease);
      }
    },
  };
};
