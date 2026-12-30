#define _GNU_SOURCE
#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <pthread.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define SK_OUTPUT_LIMIT (24 * 1024)
#define SK_MAX_LIVE 32
#define SK_MAX_RETAINED 128
#define SK_MAX_SYNC_BYTES (256 * 1024)
#define SK_ID_LEN 36

static const char *const SK_LAYERED_SUPERVISOR =
    "\"$1\" run \"$2\" </dev/null &\n"
    "srv=$!\n"
    "trap 'kill \"$srv\" 2>/dev/null || true; wait \"$srv\" 2>/dev/null || true' EXIT TERM INT\n"
    "while IFS= read -r len; do\n"
    "    [ -n \"$len\" ] || continue\n"
    "    case \"$len\" in *[!0-9]*) continue ;; esac\n"
    "    head -c \"$len\" | /bin/sh -eu || echo \"sakti-preview-sync-error\" >&2\n"
    "done\n";

typedef struct {
    uint8_t buf[SK_OUTPUT_LIMIT];
    size_t head;
    size_t len;
    pthread_mutex_t mu;
} RingBuf;

typedef struct {
    int fd;
    RingBuf *ring;
} ReaderArg;

typedef struct {
    char run_id[SK_ID_LEN + 1];
    pid_t pid;
    int control_fd; /* -1 when no live control pipe */
    RingBuf out;
    pthread_t out_thread;
    pthread_t err_thread;
    bool has_out_thread;
    bool has_err_thread;
    bool active;
} LiveRun;

typedef struct {
    char run_id[SK_ID_LEN + 1];
    int state;      /* 0=running,1=finished,2=failed,3=stopped,4=cleanup_failed */
    int has_code;
    int exit_code;
    uint8_t output[SK_OUTPUT_LIMIT];
    size_t output_len;
} RetainedRun;

static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static LiveRun g_live[SK_MAX_LIVE];
static RetainedRun g_retained[SK_MAX_RETAINED];
static size_t g_retained_head = 0;
static size_t g_retained_count = 0;

/* Optional external callback override (kept for tests/embedders). */
typedef uint32_t (*DispatchFn)(const uint8_t *, size_t, uint8_t *, size_t);
static DispatchFn g_override = NULL;

void sakti_script_process_register(uint64_t address) {
    pthread_mutex_lock(&g_mu);
    g_override = (DispatchFn)(uintptr_t)address;
    pthread_mutex_unlock(&g_mu);
}

uint32_t sakti_script_process_dispatch(const uint8_t *src, size_t len, uint8_t *out, size_t cap) {
    pthread_mutex_lock(&g_mu);
    DispatchFn cb = g_override;
    pthread_mutex_unlock(&g_mu);
    return cb == NULL ? 0 : cb(src, len, out, cap);
}

static void ring_append(RingBuf *r, const uint8_t *data, size_t n) {
    pthread_mutex_lock(&r->mu);
    for (size_t i = 0; i < n; i++) {
        size_t idx = (r->head + r->len) % SK_OUTPUT_LIMIT;
        if (r->len < SK_OUTPUT_LIMIT) {
            r->buf[idx] = data[i];
            r->len++;
        } else {
            r->buf[r->head] = data[i];
            r->head = (r->head + 1) % SK_OUTPUT_LIMIT;
        }
    }
    pthread_mutex_unlock(&r->mu);
}

static size_t ring_copy(RingBuf *r, uint8_t *dst, size_t cap) {
    pthread_mutex_lock(&r->mu);
    size_t n = r->len < cap ? r->len : cap;
    for (size_t i = 0; i < n; i++) {
        dst[i] = r->buf[(r->head + i) % SK_OUTPUT_LIMIT];
    }
    pthread_mutex_unlock(&r->mu);
    return n;
}

static void *reader_main(void *arg) {
    ReaderArg *ra = (ReaderArg *)arg;
    uint8_t chunk[4096];
    for (;;) {
        ssize_t n = read(ra->fd, chunk, sizeof(chunk));
        if (n > 0) {
            ring_append(ra->ring, chunk, (size_t)n);
        } else if (n < 0 && errno == EINTR) {
            continue;
        } else {
            break;
        }
    }
    close(ra->fd);
    free(ra);
    return NULL;
}

static char *dup_slice(const uint8_t *ptr, size_t len) {
    if (ptr == NULL || len == 0 || memchr(ptr, 0, len) != NULL) {
        return NULL;
    }
    char *s = (char *)malloc(len + 1);
    if (s == NULL) {
        return NULL;
    }
    memcpy(s, ptr, len);
    s[len] = '\0';
    return s;
}

static bool valid_run_id(const char *id) {
    if (id == NULL || strlen(id) != SK_ID_LEN) {
        return false;
    }
    for (size_t i = 0; i < SK_ID_LEN; i++) {
        unsigned char c = (unsigned char)id[i];
        if (!isxdigit(c) && c != '-') {
            return false;
        }
    }
    return true;
}

static bool valid_script_target(const char *manager, const char *name) {
    if (manager == NULL || name == NULL) {
        return false;
    }
    if (strcmp(manager, "npm") != 0 && strcmp(manager, "pnpm") != 0 &&
        strcmp(manager, "yarn") != 0 && strcmp(manager, "bun") != 0) {
        return false;
    }
    size_t len = strlen(name);
    if (len == 0 || len > 96 || name[0] == '-') {
        return false;
    }
    for (size_t i = 0; i < len; i++) {
        unsigned char c = (unsigned char)name[i];
        if (!isalnum(c) && c != ':' && c != '_' && c != '.' && c != '-') {
            return false;
        }
    }
    return true;
}

static bool valid_canonical_dir(const char *path) {
    if (path == NULL || path[0] != '/') {
        return false;
    }
    char resolved[PATH_MAX];
    if (realpath(path, resolved) == NULL) {
        return false;
    }
    struct stat st;
    if (stat(resolved, &st) != 0 || !S_ISDIR(st.st_mode)) {
        return false;
    }
    return strcmp(resolved, path) == 0;
}

static bool valid_overlay_dir(const char *path) {
    if (!valid_canonical_dir(path)) {
        return false;
    }
    return strchr(path, ':') == NULL && strchr(path, ',') == NULL;
}

static bool is_regular_file(const char *path) {
    struct stat st;
    return stat(path, &st) == 0 && S_ISREG(st.st_mode);
}

static char *find_in_path(const char *name, bool nix_only) {
    const char *env_path = getenv("PATH");
    if (env_path == NULL) {
        return NULL;
    }
    char *copy = strdup(env_path);
    if (copy == NULL) {
        return NULL;
    }
    char *save = NULL;
    char *tok = strtok_r(copy, ":", &save);
    char candidate[PATH_MAX];
    char resolved[PATH_MAX];
    while (tok != NULL) {
        if (tok[0] == '/') {
            int n = snprintf(candidate, sizeof(candidate), "%s/%s", tok, name);
            if (n > 0 && (size_t)n < sizeof(candidate)) {
                if (realpath(candidate, resolved) != NULL && is_regular_file(resolved)) {
                    if (!nix_only || strncmp(resolved, "/nix/store/", 11) == 0) {
                        free(copy);
                        return strdup(resolved);
                    }
                }
            }
        }
        tok = strtok_r(NULL, ":", &save);
    }
    free(copy);
    return NULL;
}

static char *build_nix_path(void) {
    const char *env_path = getenv("PATH");
    if (env_path == NULL) {
        return NULL;
    }
    size_t cap = strlen(env_path) + 1;
    char *out = (char *)malloc(cap);
    if (out == NULL) {
        return NULL;
    }
    out[0] = '\0';
    size_t used = 0;

    char *copy = strdup(env_path);
    if (copy == NULL) {
        free(out);
        return NULL;
    }
    char *save = NULL;
    char *tok = strtok_r(copy, ":", &save);
    char resolved[PATH_MAX];
    while (tok != NULL) {
        if (tok[0] == '/' && realpath(tok, resolved) != NULL &&
            strncmp(resolved, "/nix/store", 10) == 0) {
            size_t rlen = strlen(resolved);
            if (used + rlen + 2 > cap) {
                cap = (used + rlen + 2) * 2;
                char *next = (char *)realloc(out, cap);
                if (next == NULL) {
                    free(copy);
                    free(out);
                    return NULL;
                }
                out = next;
            }
            if (used > 0) {
                out[used++] = ':';
            }
            memcpy(out + used, resolved, rlen);
            used += rlen;
            out[used] = '\0';
        }
        tok = strtok_r(NULL, ":", &save);
    }
    free(copy);
    if (used == 0) {
        free(out);
        return NULL;
    }
    return out;
}

static void free_argv(char **argv, size_t count) {
    for (size_t i = 0; i < count; i++) {
        free(argv[i]);
    }
    free(argv);
}

static bool push_arg(char ***argv, size_t *len, size_t *cap, const char *val) {
    if (*len + 2 > *cap) {
        size_t ncap = (*cap == 0) ? 64 : (*cap * 2);
        char **nargv = (char **)realloc(*argv, ncap * sizeof(char *));
        if (nargv == NULL) {
            return false;
        }
        *argv = nargv;
        *cap = ncap;
    }
    char *dup = strdup(val);
    if (dup == NULL) {
        return false;
    }
    (*argv)[(*len)++] = dup;
    (*argv)[*len] = NULL;
    return true;
}

static bool push_bwrap_base(
    char ***argv,
    size_t *len,
    size_t *cap,
    const char *bwrap,
    const char *shell,
    const char *env_bin,
    const char *nix_path,
    bool allow_net
) {
    if (!push_arg(argv, len, cap, bwrap)) return false;
    if (allow_net) {
        if (!push_arg(argv, len, cap, "--unshare-ipc")) return false;
        if (!push_arg(argv, len, cap, "--unshare-pid")) return false;
        if (!push_arg(argv, len, cap, "--unshare-uts")) return false;
        if (!push_arg(argv, len, cap, "--unshare-cgroup-try")) return false;
        if (!push_arg(argv, len, cap, "--unshare-user")) return false;
    } else {
        if (!push_arg(argv, len, cap, "--unshare-all")) return false;
        if (!push_arg(argv, len, cap, "--unshare-user")) return false;
    }
    const char *fixed[] = {
        "--disable-userns", "--die-with-parent", "--cap-drop", "ALL", "--clearenv",
        "--ro-bind", "/nix/store", "/nix/store",
        "--dev", "/dev",
        "--size", "67108864", "--tmpfs", "/tmp",
        "--dir", "/bin", "--symlink", shell, "/bin/sh",
        "--dir", "/usr/bin", "--symlink", env_bin, "/usr/bin/env",
        "--setenv", "PATH", nix_path,
        "--setenv", "HOME", "/tmp",
        "--setenv", "TMPDIR", "/tmp",
        "--setenv", "GIT_CONFIG_NOSYSTEM", "1",
        "--setenv", "GIT_CONFIG_GLOBAL", "/dev/null",
        "--setenv", "GIT_TERMINAL_PROMPT", "0",
    };
    for (size_t i = 0; i < sizeof(fixed) / sizeof(fixed[0]); i++) {
        if (!push_arg(argv, len, cap, fixed[i])) return false;
    }
    return true;
}

static bool write_snapshot_bytes(
    int state,
    int has_code,
    int exit_code,
    const uint8_t *output,
    size_t output_len,
    uint8_t *out,
    size_t cap,
    int32_t *out_len
) {
    /* Binary header: [state:i32][has_code:i32][exit_code:i32][output_bytes...] */
    if (out == NULL || cap < 12) {
        return false;
    }
    int32_t header[3] = { state, has_code, exit_code };
    memcpy(out, header, 12);
    size_t copy = output_len < (cap - 12) ? output_len : (cap - 12);
    if (copy > 0 && output != NULL) {
        memcpy(out + 12, output, copy);
    }
    *out_len = (int32_t)(12 + copy);
    return true;
}

static RetainedRun *find_retained(const char *id) {
    for (size_t i = 0; i < g_retained_count; i++) {
        size_t idx = (g_retained_head + i) % SK_MAX_RETAINED;
        if (strcmp(g_retained[idx].run_id, id) == 0) {
            return &g_retained[idx];
        }
    }
    return NULL;
}

static void save_retained(const char *id, int state, int has_code, int exit_code, const uint8_t *out, size_t out_len) {
    size_t idx;
    if (g_retained_count < SK_MAX_RETAINED) {
        idx = (g_retained_head + g_retained_count) % SK_MAX_RETAINED;
        g_retained_count++;
    } else {
        idx = g_retained_head;
        g_retained_head = (g_retained_head + 1) % SK_MAX_RETAINED;
    }
    RetainedRun *r = &g_retained[idx];
    strncpy(r->run_id, id, SK_ID_LEN);
    r->run_id[SK_ID_LEN] = '\0';
    r->state = state;
    r->has_code = has_code;
    r->exit_code = exit_code;
    r->output_len = out_len < SK_OUTPUT_LIMIT ? out_len : SK_OUTPUT_LIMIT;
    if (r->output_len > 0) {
        memcpy(r->output, out, r->output_len);
    }
}

static LiveRun *find_live(const char *id) {
    for (size_t i = 0; i < SK_MAX_LIVE; i++) {
        if (g_live[i].active && strcmp(g_live[i].run_id, id) == 0) {
            return &g_live[i];
        }
    }
    return NULL;
}

static LiveRun *alloc_live_slot(void) {
    for (size_t i = 0; i < SK_MAX_LIVE; i++) {
        if (!g_live[i].active) {
            return &g_live[i];
        }
    }
    return NULL;
}

static int child_exited_nowait(pid_t pid, bool *done) {
    siginfo_t info;
    memset(&info, 0, sizeof(info));
    if (waitid(P_PID, (id_t)pid, &info, WEXITED | WNOHANG | WNOWAIT) != 0) {
        return -1;
    }
    *done = (info.si_pid != 0);
    return 0;
}

static void sleep_ms(int ms) {
    struct timespec ts = { 0, (long)ms * 1000000L };
    nanosleep(&ts, NULL);
}

static int spawn_into_slot(
    LiveRun *slot,
    const char *run_id,
    char *const argv[],
    const char *cwd,
    bool pipe_control,
    int inherit_fd,
    bool clear_env
) {
    int out_pipe[2] = { -1, -1 };
    int err_pipe[2] = { -1, -1 };
    int ctl_pipe[2] = { -1, -1 };
    if (pipe2(out_pipe, O_CLOEXEC) != 0 || pipe2(err_pipe, O_CLOEXEC) != 0) {
        if (out_pipe[0] >= 0) { close(out_pipe[0]); close(out_pipe[1]); }
        return -1;
    }
    if (pipe_control && pipe2(ctl_pipe, O_CLOEXEC) != 0) {
        close(out_pipe[0]); close(out_pipe[1]);
        close(err_pipe[0]); close(err_pipe[1]);
        return -1;
    }

    pid_t pid = fork();
    if (pid < 0) {
        close(out_pipe[0]); close(out_pipe[1]);
        close(err_pipe[0]); close(err_pipe[1]);
        if (pipe_control) { close(ctl_pipe[0]); close(ctl_pipe[1]); }
        return -1;
    }
    if (pid == 0) {
        setpgid(0, 0);
        if (pipe_control) {
            dup2(ctl_pipe[0], STDIN_FILENO);
            close(ctl_pipe[0]);
            close(ctl_pipe[1]);
        } else {
            int devnull = open("/dev/null", O_RDONLY);
            if (devnull >= 0) { dup2(devnull, STDIN_FILENO); close(devnull); }
        }
        dup2(out_pipe[1], STDOUT_FILENO);
        dup2(err_pipe[1], STDERR_FILENO);
        close(out_pipe[0]); close(out_pipe[1]);
        close(err_pipe[0]); close(err_pipe[1]);
        if (inherit_fd >= 0) {
            fcntl(inherit_fd, F_SETFD, 0);
        }
        if (cwd != NULL && chdir(cwd) != 0) {
            _exit(126);
        }
        if (clear_env) {
            char *empty_env[] = { NULL };
            execve(argv[0], argv, empty_env);
        } else {
            setenv("NO_COLOR", "1", 1);
            setenv("TERM", "dumb", 1);
            execv(argv[0], argv);
        }
        _exit(127);
    }

    close(out_pipe[1]);
    close(err_pipe[1]);
    if (pipe_control) {
        close(ctl_pipe[0]);
    }
    memset(slot, 0, sizeof(*slot));
    strncpy(slot->run_id, run_id, SK_ID_LEN);
    slot->pid = pid;
    slot->control_fd = pipe_control ? ctl_pipe[1] : -1;
    pthread_mutex_init(&slot->out.mu, NULL);
    slot->active = true;

    ReaderArg *oa = (ReaderArg *)malloc(sizeof(ReaderArg));
    ReaderArg *ea = (ReaderArg *)malloc(sizeof(ReaderArg));
    if (oa != NULL) {
        oa->fd = out_pipe[0];
        oa->ring = &slot->out;
        slot->has_out_thread = (pthread_create(&slot->out_thread, NULL, reader_main, oa) == 0);
        if (!slot->has_out_thread) { close(out_pipe[0]); free(oa); }
    } else {
        close(out_pipe[0]);
    }
    if (ea != NULL) {
        ea->fd = err_pipe[0];
        ea->ring = &slot->out;
        slot->has_err_thread = (pthread_create(&slot->err_thread, NULL, reader_main, ea) == 0);
        if (!slot->has_err_thread) { close(err_pipe[0]); free(ea); }
    } else {
        close(err_pipe[0]);
    }
    return 0;
}

static int cleanup_slot(LiveRun *slot, bool completed, int *state_out, int *has_code, int *exit_code, uint8_t *out_buf, size_t *out_len) {
    if (slot->control_fd >= 0) {
        close(slot->control_fd);
        slot->control_fd = -1;
    }
    int kill_rc = kill(-slot->pid, SIGKILL);
    bool group_ok = (kill_rc == 0 || errno == ESRCH);
    int status = 0;
    bool waited = false;
    for (int i = 0; i < 75; i++) {
        pid_t w = waitpid(slot->pid, &status, WNOHANG);
        if (w == slot->pid) {
            waited = true;
            break;
        }
        if (w < 0) {
            break;
        }
        sleep_ms(10);
    }
    if (slot->has_out_thread) {
        pthread_join(slot->out_thread, NULL);
        slot->has_out_thread = false;
    }
    if (slot->has_err_thread) {
        pthread_join(slot->err_thread, NULL);
        slot->has_err_thread = false;
    }
    *out_len = ring_copy(&slot->out, out_buf, SK_OUTPUT_LIMIT);
    pthread_mutex_destroy(&slot->out.mu);
    slot->active = false;

    if (group_ok && waited) {
        if (completed && WIFEXITED(status)) {
            int code = WEXITSTATUS(status);
            *state_out = (code == 0) ? 1 : 2;
            *has_code = 1;
            *exit_code = code;
        } else if (completed) {
            *state_out = 2;
            *has_code = 0;
            *exit_code = 0;
        } else {
            *state_out = 3;
            *has_code = 0;
            *exit_code = 0;
        }
    } else {
        *state_out = 4;
        *has_code = 0;
        *exit_code = 0;
    }
    return 0;
}

/* Native C-ABI entry points called directly by Blood `ScriptProcessBridge`.
 * Return values:
 *   >= 0: bytes written to `out` (binary snapshot: state:i32, has_code:i32, exit_code:i32, output[])
 *      0: poll found no active/retained run
 *     -1: launch/invalid error
 *     -2: busy
 *     -3: cleanup/sync failed
 */
int32_t sakti_script_process_start(
    const uint8_t *run_id_ptr, size_t run_id_len,
    const uint8_t *mgr_ptr, size_t mgr_len,
    const uint8_t *name_ptr, size_t name_len,
    const uint8_t *cwd_ptr, size_t cwd_len,
    uint8_t *out, size_t cap
) {
    char *run_id = dup_slice(run_id_ptr, run_id_len);
    char *mgr = dup_slice(mgr_ptr, mgr_len);
    char *name = dup_slice(name_ptr, name_len);
    char *cwd = dup_slice(cwd_ptr, cwd_len);
    int32_t rc = -1;
    if (!valid_run_id(run_id) || !valid_script_target(mgr, name) || !valid_canonical_dir(cwd)) {
        goto done;
    }
    pthread_mutex_lock(&g_mu);
    RetainedRun *ret = find_retained(run_id);
    if (ret != NULL) {
        write_snapshot_bytes(ret->state, ret->has_code, ret->exit_code, ret->output, ret->output_len, out, cap, &rc);
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    LiveRun *existing = find_live(run_id);
    if (existing != NULL) {
        uint8_t snap[SK_OUTPUT_LIMIT];
        size_t slen = ring_copy(&existing->out, snap, sizeof(snap));
        write_snapshot_bytes(0, 0, 0, snap, slen, out, cap, &rc);
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    LiveRun *slot = alloc_live_slot();
    if (slot == NULL) {
        pthread_mutex_unlock(&g_mu);
        rc = -2;
        goto done;
    }
    char *exe = find_in_path(mgr, false);
    if (exe == NULL) {
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    char *argv[] = { exe, "run", name, NULL };
    int spawned = spawn_into_slot(slot, run_id, argv, cwd, false, -1, false);
    free(exe);
    if (spawned == 0) {
        write_snapshot_bytes(0, 0, 0, NULL, 0, out, cap, &rc);
    }
    pthread_mutex_unlock(&g_mu);
done:
    free(run_id); free(mgr); free(name); free(cwd);
    return rc;
}

int32_t sakti_script_process_start_scoped(
    const uint8_t *run_id_ptr, size_t run_id_len,
    const uint8_t *mgr_ptr, size_t mgr_len,
    const uint8_t *name_ptr, size_t name_len,
    const uint8_t *cwd_ptr, size_t cwd_len,
    const uint8_t *dir_id_ptr, size_t dir_id_len,
    int32_t allow_net,
    uint8_t *out, size_t cap
) {
    char *run_id = dup_slice(run_id_ptr, run_id_len);
    char *mgr = dup_slice(mgr_ptr, mgr_len);
    char *name = dup_slice(name_ptr, name_len);
    char *cwd = dup_slice(cwd_ptr, cwd_len);
    char *dir_id = dup_slice(dir_id_ptr, dir_id_len);
    int32_t rc = -1;
    int fd = -1;
    char *bwrap = NULL, *shell = NULL, *env_bin = NULL, *exe = NULL, *nix_path = NULL;
    char **argv = NULL;
    size_t argc = 0, argcap = 0;

    if (!valid_run_id(run_id) || !valid_script_target(mgr, name) || !valid_canonical_dir(cwd) || dir_id == NULL) {
        goto done;
    }
    pthread_mutex_lock(&g_mu);
    RetainedRun *ret = find_retained(run_id);
    if (ret != NULL) {
        write_snapshot_bytes(ret->state, ret->has_code, ret->exit_code, ret->output, ret->output_len, out, cap, &rc);
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    LiveRun *existing = find_live(run_id);
    if (existing != NULL) {
        uint8_t snap[SK_OUTPUT_LIMIT];
        size_t slen = ring_copy(&existing->out, snap, sizeof(snap));
        write_snapshot_bytes(0, 0, 0, snap, slen, out, cap, &rc);
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    LiveRun *slot = alloc_live_slot();
    if (slot == NULL) {
        pthread_mutex_unlock(&g_mu);
        rc = -2;
        goto done;
    }
    fd = open(cwd, O_RDONLY | O_PATH | O_DIRECTORY | O_NOFOLLOW);
    if (fd < 0) {
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    struct stat st;
    char actual_id[64];
    if (fstat(fd, &st) != 0) {
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    snprintf(actual_id, sizeof(actual_id), "%lu:%lu", (unsigned long)st.st_dev, (unsigned long)st.st_ino);
    if (strcmp(actual_id, dir_id) != 0) {
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    bwrap = find_in_path("bwrap", true);
    shell = find_in_path("sh", true);
    env_bin = find_in_path("env", true);
    exe = find_in_path(mgr, true);
    nix_path = build_nix_path();
    if (!bwrap || !shell || !env_bin || !exe || !nix_path) {
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    char fd_str[32];
    snprintf(fd_str, sizeof(fd_str), "%d", fd);
    bool ok = push_bwrap_base(&argv, &argc, &argcap, bwrap, shell, env_bin, nix_path, allow_net != 0)
        && push_arg(&argv, &argc, &argcap, "--bind-fd")
        && push_arg(&argv, &argc, &argcap, fd_str)
        && push_arg(&argv, &argc, &argcap, "/workspace")
        && push_arg(&argv, &argc, &argcap, "--chdir")
        && push_arg(&argv, &argc, &argcap, "/workspace")
        && push_arg(&argv, &argc, &argcap, "--")
        && push_arg(&argv, &argc, &argcap, exe)
        && push_arg(&argv, &argc, &argcap, "run")
        && push_arg(&argv, &argc, &argcap, name);
    if (!ok) {
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    if (spawn_into_slot(slot, run_id, argv, NULL, false, fd, true) == 0) {
        write_snapshot_bytes(0, 0, 0, NULL, 0, out, cap, &rc);
    }
    pthread_mutex_unlock(&g_mu);
done:
    if (fd >= 0) close(fd);
    free_argv(argv, argc);
    free(bwrap); free(shell); free(env_bin); free(exe); free(nix_path);
    free(run_id); free(mgr); free(name); free(cwd); free(dir_id);
    return rc;
}

int32_t sakti_script_process_start_layered(
    const uint8_t *run_id_ptr, size_t run_id_len,
    const uint8_t *mgr_ptr, size_t mgr_len,
    const uint8_t *name_ptr, size_t name_len,
    const uint8_t *base_ptr, size_t base_len,
    const uint8_t *upper_ptr, size_t upper_len,
    const uint8_t *work_ptr, size_t work_len,
    int32_t allow_net,
    uint8_t *out, size_t cap
) {
    char *run_id = dup_slice(run_id_ptr, run_id_len);
    char *mgr = dup_slice(mgr_ptr, mgr_len);
    char *name = dup_slice(name_ptr, name_len);
    char *base = dup_slice(base_ptr, base_len);
    char *upper = dup_slice(upper_ptr, upper_len);
    char *work = dup_slice(work_ptr, work_len);
    int32_t rc = -1;
    char *bwrap = NULL, *shell = NULL, *env_bin = NULL, *exe = NULL, *nix_path = NULL;
    char **argv = NULL;
    size_t argc = 0, argcap = 0;

    if (!valid_run_id(run_id) || !valid_script_target(mgr, name) ||
        !valid_overlay_dir(base) || !valid_overlay_dir(upper) || !valid_overlay_dir(work) ||
        strcmp(base, upper) == 0 || strcmp(base, work) == 0 || strcmp(upper, work) == 0) {
        goto done;
    }
    pthread_mutex_lock(&g_mu);
    RetainedRun *ret = find_retained(run_id);
    if (ret != NULL) {
        write_snapshot_bytes(ret->state, ret->has_code, ret->exit_code, ret->output, ret->output_len, out, cap, &rc);
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    LiveRun *existing = find_live(run_id);
    if (existing != NULL) {
        uint8_t snap[SK_OUTPUT_LIMIT];
        size_t slen = ring_copy(&existing->out, snap, sizeof(snap));
        write_snapshot_bytes(0, 0, 0, snap, slen, out, cap, &rc);
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    LiveRun *slot = alloc_live_slot();
    if (slot == NULL) {
        pthread_mutex_unlock(&g_mu);
        rc = -2;
        goto done;
    }
    bwrap = find_in_path("bwrap", true);
    shell = find_in_path("sh", true);
    env_bin = find_in_path("env", true);
    exe = find_in_path(mgr, true);
    nix_path = build_nix_path();
    if (!bwrap || !shell || !env_bin || !exe || !nix_path) {
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    bool ok = push_bwrap_base(&argv, &argc, &argcap, bwrap, shell, env_bin, nix_path, allow_net != 0)
        && push_arg(&argv, &argc, &argcap, "--overlay-src")
        && push_arg(&argv, &argc, &argcap, base)
        && push_arg(&argv, &argc, &argcap, "--overlay")
        && push_arg(&argv, &argc, &argcap, upper)
        && push_arg(&argv, &argc, &argcap, work)
        && push_arg(&argv, &argc, &argcap, "/workspace")
        && push_arg(&argv, &argc, &argcap, "--chdir")
        && push_arg(&argv, &argc, &argcap, "/workspace")
        && push_arg(&argv, &argc, &argcap, "--")
        && push_arg(&argv, &argc, &argcap, "/bin/sh")
        && push_arg(&argv, &argc, &argcap, "-c")
        && push_arg(&argv, &argc, &argcap, SK_LAYERED_SUPERVISOR)
        && push_arg(&argv, &argc, &argcap, "sakti-preview")
        && push_arg(&argv, &argc, &argcap, exe)
        && push_arg(&argv, &argc, &argcap, name);
    if (!ok) {
        pthread_mutex_unlock(&g_mu);
        goto done;
    }
    if (spawn_into_slot(slot, run_id, argv, NULL, true, -1, true) == 0) {
        write_snapshot_bytes(0, 0, 0, NULL, 0, out, cap, &rc);
    }
    pthread_mutex_unlock(&g_mu);
done:
    free_argv(argv, argc);
    free(bwrap); free(shell); free(env_bin); free(exe); free(nix_path);
    free(run_id); free(mgr); free(name); free(base); free(upper); free(work);
    return rc;
}

int32_t sakti_script_process_sync_layered(
    const uint8_t *run_id_ptr, size_t run_id_len,
    const uint8_t *script_ptr, size_t script_len,
    uint8_t *out, size_t cap
) {
    char *run_id = dup_slice(run_id_ptr, run_id_len);
    int32_t rc = -3;
    if (!valid_run_id(run_id) || script_ptr == NULL || script_len == 0 || script_len > SK_MAX_SYNC_BYTES) {
        free(run_id);
        return -3;
    }
    pthread_mutex_lock(&g_mu);
    LiveRun *slot = find_live(run_id);
    if (slot == NULL || slot->control_fd < 0) {
        pthread_mutex_unlock(&g_mu);
        free(run_id);
        return -3;
    }
    bool done = false;
    if (child_exited_nowait(slot->pid, &done) != 0 || done) {
        pthread_mutex_unlock(&g_mu);
        free(run_id);
        return -3;
    }
    char hdr[64];
    int hlen = snprintf(hdr, sizeof(hdr), "%zu\n", script_len);
    if (hlen <= 0) {
        pthread_mutex_unlock(&g_mu);
        free(run_id);
        return -3;
    }
    /* Write length header + script bytes atomically while holding g_mu. */
    size_t sent = 0;
    while (sent < (size_t)hlen) {
        ssize_t n = write(slot->control_fd, hdr + sent, (size_t)hlen - sent);
        if (n <= 0) {
            if (n < 0 && errno == EINTR) continue;
            pthread_mutex_unlock(&g_mu);
            free(run_id);
            return -3;
        }
        sent += (size_t)n;
    }
    sent = 0;
    while (sent < script_len) {
        ssize_t n = write(slot->control_fd, script_ptr + sent, script_len - sent);
        if (n <= 0) {
            if (n < 0 && errno == EINTR) continue;
            pthread_mutex_unlock(&g_mu);
            free(run_id);
            return -3;
        }
        sent += (size_t)n;
    }
    uint8_t snap[SK_OUTPUT_LIMIT];
    size_t slen = ring_copy(&slot->out, snap, sizeof(snap));
    write_snapshot_bytes(0, 0, 0, snap, slen, out, cap, &rc);
    pthread_mutex_unlock(&g_mu);
    free(run_id);
    return rc;
}

int32_t sakti_script_process_poll_or_stop(
    const uint8_t *run_id_ptr, size_t run_id_len,
    int32_t stop_now,
    uint8_t *out, size_t cap
) {
    char *run_id = dup_slice(run_id_ptr, run_id_len);
    int32_t rc = stop_now ? -3 : 0;
    if (!valid_run_id(run_id)) {
        free(run_id);
        return -1;
    }
    pthread_mutex_lock(&g_mu);
    RetainedRun *ret = find_retained(run_id);
    if (ret != NULL) {
        write_snapshot_bytes(ret->state, ret->has_code, ret->exit_code, ret->output, ret->output_len, out, cap, &rc);
        pthread_mutex_unlock(&g_mu);
        free(run_id);
        return rc;
    }
    LiveRun *slot = find_live(run_id);
    if (slot == NULL) {
        pthread_mutex_unlock(&g_mu);
        free(run_id);
        return stop_now ? -3 : 0;
    }
    bool completed = false;
    if (child_exited_nowait(slot->pid, &completed) != 0) {
        pthread_mutex_unlock(&g_mu);
        free(run_id);
        return -3;
    }
    if (!stop_now && !completed) {
        uint8_t snap[SK_OUTPUT_LIMIT];
        size_t slen = ring_copy(&slot->out, snap, sizeof(snap));
        write_snapshot_bytes(0, 0, 0, snap, slen, out, cap, &rc);
        pthread_mutex_unlock(&g_mu);
        free(run_id);
        return rc;
    }
    int state = 3, has_code = 0, exit_code = 0;
    uint8_t snap[SK_OUTPUT_LIMIT];
    size_t slen = 0;
    cleanup_slot(slot, completed, &state, &has_code, &exit_code, snap, &slen);
    save_retained(run_id, state, has_code, exit_code, snap, slen);
    write_snapshot_bytes(state, has_code, exit_code, snap, slen, out, cap, &rc);
    pthread_mutex_unlock(&g_mu);
    free(run_id);
    return rc;
}
