#define _GNU_SOURCE
#include <errno.h>
#include <poll.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

int32_t sakti_pi_lifecycle_listen(const uint8_t *path, size_t len) {
    if (path == NULL || len == 0) return -1;
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    if (len >= sizeof(addr.sun_path)) return -1;
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, path, len);
    addr.sun_path[len] = '\0';

    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    if (fd < 0) return -1;
    (void)unlink(addr.sun_path);
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        close(fd);
        return -1;
    }
    if (chmod(addr.sun_path, 0600) != 0) {
        unlink(addr.sun_path);
        close(fd);
        return -1;
    }
    if (listen(fd, 8) != 0) {
        unlink(addr.sun_path);
        close(fd);
        return -1;
    }
    return fd;
}

int32_t sakti_pi_lifecycle_accept(int32_t listen_fd) {
    if (listen_fd < 0) return -1;
    int fd = accept4(listen_fd, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);
    if (fd < 0) return -1;
    return fd;
}

int32_t sakti_pi_lifecycle_read(int32_t client_fd, uint8_t *buf, size_t cap) {
    if (client_fd < 0 || buf == NULL || cap == 0) return -2;
    ssize_t n = recv(client_fd, buf, cap, MSG_DONTWAIT);
    if (n > 0) return (int32_t)n;
    if (n == 0) return 0;
    if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) return -1;
    return -2;
}

int32_t sakti_pi_lifecycle_write(int32_t client_fd, const uint8_t *buf, size_t len) {
    if (client_fd < 0 || (buf == NULL && len > 0)) return -1;
    size_t sent = 0;
    int spins = 0;
    while (sent < len) {
        ssize_t n = send(client_fd, buf + sent, len - sent, MSG_NOSIGNAL);
        if (n > 0) {
            sent += (size_t)n;
            spins = 0;
            continue;
        }
        if (n < 0 && (errno == EINTR || errno == EAGAIN || errno == EWOULDBLOCK)) {
            if (++spins > 50) return -1;
            struct pollfd pfd;
            pfd.fd = client_fd;
            pfd.events = POLLOUT;
            pfd.revents = 0;
            int pr = poll(&pfd, 1, 100);
            if (pr <= 0) return -1;
            continue;
        }
        return -1;
    }
    return 0;
}

void sakti_pi_lifecycle_close(int32_t fd) {
    if (fd >= 0) close(fd);
}

void sakti_pi_lifecycle_unlink(const uint8_t *path, size_t len) {
    if (path == NULL || len == 0) return;
    struct sockaddr_un addr;
    if (len >= sizeof(addr.sun_path)) return;
    memcpy(addr.sun_path, path, len);
    addr.sun_path[len] = '\0';
    (void)unlink(addr.sun_path);
}
