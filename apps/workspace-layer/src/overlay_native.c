#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <sched.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#ifdef __linux__
#include <linux/capability.h>
#include <linux/mount.h>
#include <sys/mount.h>
#include <sys/prctl.h>
#include <sys/syscall.h>

#define SK_WL_MAX_LAYERS 500u

static int sys_fsopen(const char *fs, unsigned int flags) {
    return (int)syscall(SYS_fsopen, fs, flags);
}

static int sys_fsconfig(int fd, unsigned int cmd, const char *key, const void *val, int aux) {
    return (int)syscall(SYS_fsconfig, fd, cmd, key, val, aux);
}

static int sys_fsmount(int fd, unsigned int flags, unsigned int attr_flags) {
    return (int)syscall(SYS_fsmount, fd, flags, attr_flags);
}

static int sys_move_mount(int from_dfd, const char *from_path, int to_dfd, const char *to_path, unsigned int flags) {
    return (int)syscall(SYS_move_mount, from_dfd, from_path, to_dfd, to_path, flags);
}

static int64_t monotonic_ms(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0;
    }
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000);
}

static void drop_all_caps(void) {
    struct __user_cap_header_struct hdr;
    struct __user_cap_data_struct data[2];
    memset(&hdr, 0, sizeof(hdr));
    memset(data, 0, sizeof(data));
    hdr.version = _LINUX_CAPABILITY_VERSION_3;
    hdr.pid = 0;
    (void)syscall(SYS_capset, &hdr, data);
}

static void apply_minimal_env(const char *path_env) {
    (void)clearenv();
    (void)setenv("HOME", "/tmp", 1);
    (void)setenv("TMPDIR", "/tmp", 1);
    (void)setenv("PATH", (path_env && path_env[0] != '\0') ? path_env : "/usr/bin:/bin", 1);
    (void)setenv("LANG", "C.UTF-8", 1);
    (void)setenv("TERM", "dumb", 1);
    (void)setenv("GIT_CONFIG_NOSYSTEM", "1", 1);
    (void)setenv("GIT_CONFIG_GLOBAL", "/dev/null", 1);
    (void)setenv("GIT_TERMINAL_PROMPT", "0", 1);
}

static int write_text_file(const char *path, const char *text) {
    int fd = open(path, O_WRONLY | O_CLOEXEC);
    if (fd < 0) {
        return -1;
    }
    size_t len = strlen(text);
    ssize_t n = write(fd, text, len);
    int saved = errno;
    close(fd);
    errno = saved;
    return (n == (ssize_t)len) ? 0 : -1;
}

static int setup_user_and_mount_ns(uid_t uid, gid_t gid, int unshare_net) {
    int ns_flags = CLONE_NEWUSER | CLONE_NEWNS | CLONE_NEWPID;
    if (unshare_net) {
        ns_flags |= CLONE_NEWNET;
    }
    if (unshare(ns_flags) != 0) {
        return -errno;
    }
    if (write_text_file("/proc/self/setgroups", "deny\n") != 0) {
        return -errno;
    }
    char map[64];
    snprintf(map, sizeof(map), "0 %u 1\n", (unsigned)uid);
    if (write_text_file("/proc/self/uid_map", map) != 0) {
        return -errno;
    }
    snprintf(map, sizeof(map), "0 %u 1\n", (unsigned)gid);
    if (write_text_file("/proc/self/gid_map", map) != 0) {
        return -errno;
    }
    if (mount(NULL, "/", NULL, MS_REC | MS_PRIVATE, NULL) != 0) {
        return -errno;
    }
    return 0;
}

static int mkdir_p(const char *path, mode_t mode) {
    char buf[4096];
    size_t len = strlen(path);
    if (len == 0 || len >= sizeof(buf)) {
        return -ENAMETOOLONG;
    }
    memcpy(buf, path, len + 1);
    for (char *p = buf + 1; *p != '\0'; p++) {
        if (*p == '/') {
            *p = '\0';
            if (mkdir(buf, mode) != 0 && errno != EEXIST) {
                return -errno;
            }
            *p = '/';
        }
    }
    if (mkdir(buf, mode) != 0 && errno != EEXIST) {
        return -errno;
    }
    return 0;
}

static void mirror_host_entry(const char *root, const char *name) {
    struct stat st;
    if (lstat(name, &st) != 0) {
        return;
    }
    char dst[4096];
    int n = snprintf(dst, sizeof(dst), "%s%s", root, name);
    if (n <= 0 || (size_t)n >= sizeof(dst)) {
        return;
    }
    if (S_ISLNK(st.st_mode)) {
        char link_target[4096];
        ssize_t r = readlink(name, link_target, sizeof(link_target) - 1);
        if (r > 0) {
            link_target[r] = '\0';
            (void)symlink(link_target, dst);
        }
        return;
    }
    if (S_ISDIR(st.st_mode)) {
        if (mkdir(dst, 0755) != 0 && errno != EEXIST) {
            return;
        }
        (void)mount(name, dst, NULL, MS_BIND | MS_REC, NULL);
        if (strcmp(name, "/dev") != 0) {
            (void)mount(NULL, dst, NULL, MS_BIND | MS_REC | MS_REMOUNT | MS_RDONLY, NULL);
        }
    }
}

static uint32_t read_u32_le(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static void write_u32_le(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)(v & 0xffu);
    p[1] = (uint8_t)((v >> 8) & 0xffu);
    p[2] = (uint8_t)((v >> 16) & 0xffu);
    p[3] = (uint8_t)((v >> 24) & 0xffu);
}

static const char *next_cstr(const uint8_t *buf, size_t len, size_t *pos) {
    if (*pos >= len) {
        return NULL;
    }
    const char *start = (const char *)(buf + *pos);
    const void *nul = memchr(start, '\0', len - *pos);
    if (nul == NULL) {
        return NULL;
    }
    *pos = (size_t)((const uint8_t *)nul - buf) + 1;
    return start;
}

// Returns 1 when Linux 6.8+ unprivileged fsopen("overlay") + lowerdir+ is usable.
int32_t sk_wl_native_probe(void) {
    uid_t uid = geteuid();
    gid_t gid = getegid();
    pid_t pid = fork();
    if (pid < 0) {
        return 0;
    }
    if (pid == 0) {
        if (setup_user_and_mount_ns(uid, gid, 0) != 0) {
            _exit(1);
        }
        int fsfd = sys_fsopen("overlay", 0);
        if (fsfd < 0) {
            _exit(2);
        }
        if (sys_fsconfig(fsfd, FSCONFIG_SET_FLAG, "userxattr", NULL, 0) != 0) {
            close(fsfd);
            _exit(3);
        }
        int lfd = open("/usr", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        if (lfd < 0) {
            lfd = open("/", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
        }
        if (lfd < 0) {
            close(fsfd);
            _exit(4);
        }
        int ok = sys_fsconfig(fsfd, FSCONFIG_SET_FD, "lowerdir+", NULL, lfd);
        close(lfd);
        close(fsfd);
        _exit(ok == 0 ? 0 : 5);
    }
    int status = 0;
    while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {}
    return (WIFEXITED(status) && WEXITSTATUS(status) == 0) ? 1 : 0;
}

// Hardened Linux 6.8+ New Mount API executor (`fsopen` + `lowerdir+` FDs).
// Enforces: own process group, timeout killing entire group, clearenv with
// minimal safe environment, PR_SET_NO_NEW_PRIVS, and full capability drop.
//
// Request format:
//   [flags: u8] (bit0 = read_write, bit1 = unshare_net)
//   [timeout_ms: u32_le] (0 = no timeout)
//   [mount_path\0][shell_bin\0][command\0][upper_dir\0][work_dir\0][path_env\0]
//   [layer_count: u32_le]
//   [layer_0\0]...[layer_{n-1}\0]   (newest first)
//
// Response format:
//   [exit_code: i32_le][timed_out: u8][stdout_len: u32_le][stderr_len: u32_le][stdout][stderr]
// Returns bytes written (>= 13), or negative errno on internal failure.
int64_t sk_wl_native_exec(const uint8_t *req, size_t req_len, uint8_t *out, size_t out_cap) {
    if (req == NULL || out == NULL || out_cap < 13 || req_len < 11) {
        return -EINVAL;
    }

    size_t pos = 0;
    uint8_t flags = req[pos++];
    int is_rw = (flags & 1u) != 0;
    int unshare_net = (flags & 2u) != 0;
    uint32_t timeout_ms = read_u32_le(req + pos);
    pos += 4;

    const char *mount_path = next_cstr(req, req_len, &pos);
    const char *shell_bin = next_cstr(req, req_len, &pos);
    const char *command = next_cstr(req, req_len, &pos);
    const char *upper_dir = next_cstr(req, req_len, &pos);
    const char *work_dir = next_cstr(req, req_len, &pos);
    const char *path_env = next_cstr(req, req_len, &pos);
    if (!mount_path || !shell_bin || !command || !upper_dir || !work_dir || !path_env) {
        return -EINVAL;
    }
    if (mount_path[0] != '/' || pos + 4 > req_len) {
        return -EINVAL;
    }
    uint32_t layer_count = read_u32_le(req + pos);
    pos += 4;
    if (layer_count == 0 || layer_count > SK_WL_MAX_LAYERS) {
        return -EINVAL;
    }

    const char *layers[SK_WL_MAX_LAYERS];
    for (uint32_t i = 0; i < layer_count; i++) {
        layers[i] = next_cstr(req, req_len, &pos);
        if (!layers[i] || layers[i][0] == '\0') {
            return -EINVAL;
        }
    }

    int out_pipe[2] = {-1, -1};
    int err_pipe[2] = {-1, -1};
    if (pipe2(out_pipe, O_CLOEXEC) != 0) {
        return -errno;
    }
    if (pipe2(err_pipe, O_CLOEXEC) != 0) {
        int saved = errno;
        close(out_pipe[0]);
        close(out_pipe[1]);
        return -saved;
    }

    uid_t uid = geteuid();
    gid_t gid = getegid();
    pid_t parent_pid = getpid();
    pid_t child = fork();
    if (child < 0) {
        int saved = errno;
        close(out_pipe[0]);
        close(out_pipe[1]);
        close(err_pipe[0]);
        close(err_pipe[1]);
        return -saved;
    }

    if (child == 0) {
        (void)setpgid(0, 0);
        (void)prctl(PR_SET_PDEATHSIG, SIGKILL);
        if (getppid() != parent_pid) {
            _exit(127);
        }
        close(out_pipe[0]);
        close(err_pipe[0]);
        if (dup2(out_pipe[1], STDOUT_FILENO) < 0 || dup2(err_pipe[1], STDERR_FILENO) < 0) {
            _exit(126);
        }
        close(out_pipe[1]);
        close(err_pipe[1]);

        int rc = setup_user_and_mount_ns(uid, gid, unshare_net);
        if (rc != 0) {
            fprintf(stderr, "workspace-layer native setup_ns failed: %s\n", strerror(-rc));
            _exit(125);
        }

        if (mount("tmpfs", "/tmp", "tmpfs", 0, "mode=0755") != 0) {
            fprintf(stderr, "workspace-layer private /tmp mount failed: %s\n", strerror(errno));
            _exit(124);
        }
        const char *root = "/tmp/.sk-r";
        if (mkdir(root, 0755) != 0) {
            _exit(124);
        }
        if (mount("tmpfs", root, "tmpfs", 0, "mode=0755") != 0) {
            _exit(124);
        }

        int fsfd = sys_fsopen("overlay", 0);
        if (fsfd < 0) {
            fprintf(stderr, "workspace-layer fsopen failed: %s\n", strerror(errno));
            _exit(123);
        }
        if (sys_fsconfig(fsfd, FSCONFIG_SET_FLAG, "userxattr", NULL, 0) != 0) {
            fprintf(stderr, "workspace-layer userxattr failed: %s\n", strerror(errno));
            _exit(123);
        }
        for (uint32_t i = 0; i < layer_count; i++) {
            int lfd = open(layers[i], O_RDONLY | O_DIRECTORY | O_CLOEXEC);
            if (lfd < 0) {
                fprintf(stderr, "workspace-layer open layer %s failed: %s\n", layers[i], strerror(errno));
                _exit(122);
            }
            if (sys_fsconfig(fsfd, FSCONFIG_SET_FD, "lowerdir+", NULL, lfd) != 0) {
                fprintf(stderr, "workspace-layer lowerdir+ %s failed: %s\n", layers[i], strerror(errno));
                close(lfd);
                _exit(122);
            }
            close(lfd);
        }
        if (is_rw) {
            int ufd = open(upper_dir, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
            if (ufd < 0) {
                _exit(121);
            }
            if (sys_fsconfig(fsfd, FSCONFIG_SET_FD, "upperdir", NULL, ufd) != 0) {
                close(ufd);
                _exit(121);
            }
            close(ufd);

            int wfd = open(work_dir, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
            if (wfd < 0) {
                _exit(121);
            }
            if (sys_fsconfig(fsfd, FSCONFIG_SET_FD, "workdir", NULL, wfd) != 0) {
                close(wfd);
                _exit(121);
            }
            close(wfd);
        }
        if (sys_fsconfig(fsfd, FSCONFIG_CMD_CREATE, NULL, NULL, 0) != 0) {
            fprintf(stderr, "workspace-layer cmd_create failed: %s\n", strerror(errno));
            _exit(120);
        }
        unsigned int mnt_attrs = is_rw ? 0u : (unsigned int)MOUNT_ATTR_RDONLY;
        int mfd = sys_fsmount(fsfd, 0, mnt_attrs);
        close(fsfd);
        if (mfd < 0) {
            _exit(120);
        }

        mirror_host_entry(root, "/usr");
        mirror_host_entry(root, "/etc");
        mirror_host_entry(root, "/nix");
        mirror_host_entry(root, "/lib");
        mirror_host_entry(root, "/lib64");
        mirror_host_entry(root, "/bin");
        mirror_host_entry(root, "/sbin");
        mirror_host_entry(root, "/dev");

        char inner_tmp[4096];
        char inner_proc[4096];
        char target[4096];
        snprintf(inner_tmp, sizeof(inner_tmp), "%s/tmp", root);
        snprintf(inner_proc, sizeof(inner_proc), "%s/proc", root);
        snprintf(target, sizeof(target), "%s%s", root, mount_path);
        (void)mkdir_p(inner_tmp, 01777);
        (void)mkdir_p(inner_proc, 0755);
        if (mkdir_p(target, 0755) != 0) {
            _exit(119);
        }
        (void)mount("tmpfs", inner_tmp, "tmpfs", 0, "mode=1777");

        if (sys_move_mount(mfd, "", AT_FDCWD, target, MOVE_MOUNT_F_EMPTY_PATH) != 0) {
            close(mfd);
            _exit(119);
        }
        close(mfd);

        pid_t grand = fork();
        if (grand < 0) {
            _exit(118);
        }
        if (grand == 0) {
            (void)prctl(PR_SET_PDEATHSIG, SIGKILL);
            (void)mount("proc", inner_proc, "proc", 0, NULL);
            if (chroot(root) != 0 || chdir(mount_path) != 0) {
                fprintf(stderr, "workspace-layer chroot/chdir failed: %s\n", strerror(errno));
                _exit(117);
            }
            // Harden before exec: no new privileges, zero caps, minimal env.
            (void)prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
            drop_all_caps();
            apply_minimal_env(path_env);

            char *argv[] = {(char *)shell_bin, "-c", (char *)command, NULL};
            execv(shell_bin, argv);
            fprintf(stderr, "workspace-layer execv %s failed: %s\n", shell_bin, strerror(errno));
            _exit(127);
        }
        int gstatus = 0;
        while (waitpid(grand, &gstatus, 0) < 0 && errno == EINTR) {}
        if (WIFEXITED(gstatus)) {
            _exit(WEXITSTATUS(gstatus));
        }
        if (WIFSIGNALED(gstatus)) {
            _exit(128 + WTERMSIG(gstatus));
        }
        _exit(1);
    }

    // Ensure child owns its process group before sending timeout kills.
    (void)setpgid(child, child);
    close(out_pipe[1]);
    close(err_pipe[1]);

    size_t max_payload = out_cap - 13;
    size_t out_len = 0;
    size_t err_len = 0;
    uint8_t *out_dst = out + 13;
    uint8_t *err_buf = (uint8_t *)malloc(max_payload > 0 ? max_payload : 1);
    if (err_buf == NULL) {
        (void)kill(-child, SIGKILL);
        close(out_pipe[0]);
        close(err_pipe[0]);
        int st = 0;
        while (waitpid(child, &st, 0) < 0 && errno == EINTR) {}
        return -ENOMEM;
    }

    int64_t deadline = (timeout_ms > 0) ? (monotonic_ms() + (int64_t)timeout_ms) : 0;
    int timed_out = 0;
    int out_open = 1;
    int err_open = 1;
    uint8_t discard[4096];
    while (out_open || err_open) {
        int poll_ms = -1;
        if (deadline > 0) {
            int64_t rem = deadline - monotonic_ms();
            if (rem <= 0) {
                timed_out = 1;
                (void)kill(-child, SIGKILL);
                (void)kill(child, SIGKILL);
                break;
            }
            poll_ms = (rem > 50) ? 50 : (int)rem;
        }
        struct pollfd pfds[2];
        int nfds = 0;
        int out_idx = -1;
        int err_idx = -1;
        if (out_open) {
            out_idx = nfds;
            pfds[nfds].fd = out_pipe[0];
            pfds[nfds].events = POLLIN;
            nfds++;
        }
        if (err_open) {
            err_idx = nfds;
            pfds[nfds].fd = err_pipe[0];
            pfds[nfds].events = POLLIN;
            nfds++;
        }
        int pr = poll(pfds, (nfds_t)nfds, poll_ms);
        if (pr < 0) {
            if (errno == EINTR) {
                continue;
            }
            break;
        }
        if (pr == 0) {
            continue;
        }
        if (out_idx >= 0 && (pfds[out_idx].revents & (POLLIN | POLLHUP | POLLERR))) {
            size_t avail = (out_len < max_payload) ? (max_payload - out_len) : 0;
            ssize_t n = avail > 0
                ? read(out_pipe[0], out_dst + out_len, avail)
                : read(out_pipe[0], discard, sizeof(discard));
            if (n > 0 && avail > 0) {
                out_len += (size_t)n;
            } else if (n <= 0 && !(n < 0 && errno == EINTR)) {
                out_open = 0;
            }
        }
        if (err_idx >= 0 && (pfds[err_idx].revents & (POLLIN | POLLHUP | POLLERR))) {
            size_t err_cap = (max_payload > out_len) ? (max_payload - out_len) : 0;
            size_t avail = (err_len < err_cap) ? (err_cap - err_len) : 0;
            ssize_t n = avail > 0
                ? read(err_pipe[0], err_buf + err_len, avail)
                : read(err_pipe[0], discard, sizeof(discard));
            if (n > 0 && avail > 0) {
                err_len += (size_t)n;
            } else if (n <= 0 && !(n < 0 && errno == EINTR)) {
                err_open = 0;
            }
        }
    }
    close(out_pipe[0]);
    close(err_pipe[0]);

    int status = 0;
    while (waitpid(child, &status, 0) < 0 && errno == EINTR) {}
    int32_t exit_code = timed_out ? 124
        : (WIFEXITED(status) ? WEXITSTATUS(status)
        : (WIFSIGNALED(status) ? -(WTERMSIG(status)) : -1));

    size_t final_err_len = err_len;
    if (out_len + final_err_len > max_payload) {
        final_err_len = max_payload - out_len;
    }
    if (final_err_len > 0) {
        memcpy(out_dst + out_len, err_buf, final_err_len);
    }
    free(err_buf);

    write_u32_le(out + 0, (uint32_t)exit_code);
    out[4] = (uint8_t)(timed_out ? 1u : 0u);
    write_u32_le(out + 5, (uint32_t)out_len);
    write_u32_le(out + 9, (uint32_t)final_err_len);
    return (int64_t)(13 + out_len + final_err_len);
}

#else

int32_t sk_wl_native_probe(void) {
    return 0;
}

int64_t sk_wl_native_exec(const uint8_t *req, size_t req_len, uint8_t *out, size_t out_cap) {
    (void)req;
    (void)req_len;
    (void)out;
    (void)out_cap;
    return -ENOSYS;
}

#endif
