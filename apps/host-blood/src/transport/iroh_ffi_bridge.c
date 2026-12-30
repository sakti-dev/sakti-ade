#include <dlfcn.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

typedef int32_t (*FnPeerId)(const uint8_t *, size_t, uint8_t *, size_t, uint8_t *, size_t);
typedef uint64_t (*FnStart)(const uint8_t *, size_t, uint8_t *, size_t, uint8_t *, size_t);
typedef int32_t (*FnNextEvent)(uint64_t, uint32_t, int32_t *, uint64_t *, uint64_t *, uint8_t *, size_t);
typedef int32_t (*FnReplyRequest)(uint64_t, uint64_t, const uint8_t *, size_t);
typedef int32_t (*FnReplyPoll)(uint64_t, uint64_t, int32_t, uint64_t, uint64_t, const uint8_t *, size_t);
typedef void (*FnStop)(uint64_t);

static void *g_iroh_lib = NULL;
static FnPeerId g_peer_id = NULL;
static FnStart g_start = NULL;
static FnNextEvent g_next_event = NULL;
static FnReplyRequest g_reply_request = NULL;
static FnReplyPoll g_reply_poll = NULL;
static FnStop g_stop = NULL;
static volatile sig_atomic_t g_stop_requested = 0;

static void handle_stop_signal(int _sig) {
    (void)_sig;
    g_stop_requested = 1;
}

static void install_stop_signals(void) {
    struct sigaction sa;
    sa.sa_handler = handle_stop_signal;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = 0;
    sigaction(SIGTERM, &sa, NULL);
    sigaction(SIGINT, &sa, NULL);
}

static int load_iroh_ffi(void) {
    if (g_iroh_lib != NULL) {
        return 0;
    }
    const char *path = getenv("SAKTI_IROH_FFI_LIB");
    if (path == NULL || path[0] == '\0') {
        path = "libsakti_iroh_ffi.so";
    }
    void *handle = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (handle == NULL) {
        return -1;
    }
    g_peer_id = (FnPeerId)dlsym(handle, "sakti_iroh_ffi_peer_id");
    g_start = (FnStart)dlsym(handle, "sakti_iroh_ffi_start");
    g_next_event = (FnNextEvent)dlsym(handle, "sakti_iroh_ffi_next_event");
    g_reply_request = (FnReplyRequest)dlsym(handle, "sakti_iroh_ffi_reply_request");
    g_reply_poll = (FnReplyPoll)dlsym(handle, "sakti_iroh_ffi_reply_poll");
    g_stop = (FnStop)dlsym(handle, "sakti_iroh_ffi_stop");
    if (!g_peer_id || !g_start || !g_next_event || !g_reply_request || !g_reply_poll || !g_stop) {
        dlclose(handle);
        return -1;
    }
    g_iroh_lib = handle;
    return 0;
}

int32_t sakti_iroh_bridge_peer_id(
    const uint8_t *dir_ptr, size_t dir_len,
    uint8_t *out_ptr, size_t out_cap,
    uint8_t *err_ptr, size_t err_cap
) {
    if (load_iroh_ffi() != 0) {
        return -1;
    }
    return g_peer_id(dir_ptr, dir_len, out_ptr, out_cap, err_ptr, err_cap);
}

uint64_t sakti_iroh_bridge_start(
    const uint8_t *cfg_ptr, size_t cfg_len,
    uint8_t *addr_ptr, size_t addr_cap,
    uint8_t *err_ptr, size_t err_cap
) {
    if (load_iroh_ffi() != 0) {
        return 0;
    }
    g_stop_requested = 0;
    install_stop_signals();
    return g_start(cfg_ptr, cfg_len, addr_ptr, addr_cap, err_ptr, err_cap);
}

int32_t sakti_iroh_bridge_next_event(
    uint64_t handle, uint32_t timeout_ms,
    int32_t *kind_out, size_t kind_len,
    uint64_t *id_out, size_t id_len,
    uint64_t *cursor_out, size_t cursor_len,
    uint8_t *body_out, size_t body_cap
) {
    if (load_iroh_ffi() != 0 || kind_len < 1 || id_len < 1 || cursor_len < 2) {
        return -1;
    }
    if (g_stop_requested) {
        *kind_out = -1;
        return -1;
    }
    int32_t rc = g_next_event(handle, timeout_ms, kind_out, id_out, cursor_out, body_out, body_cap);
    if (g_stop_requested) {
        *kind_out = -1;
        return -1;
    }
    return rc;
}

int32_t sakti_iroh_bridge_reply_request(
    uint64_t handle, uint64_t id,
    const uint8_t *body_ptr, size_t body_len
) {
    if (load_iroh_ffi() != 0) {
        return -1;
    }
    return g_reply_request(handle, id, body_ptr, body_len);
}

int32_t sakti_iroh_bridge_reply_poll(
    uint64_t handle, uint64_t id, int32_t status, uint64_t c0, uint64_t c1,
    const uint8_t *body_ptr, size_t body_len
) {
    if (load_iroh_ffi() != 0) {
        return -1;
    }
    return g_reply_poll(handle, id, status, c0, c1, body_ptr, body_len);
}

void sakti_iroh_bridge_stop(uint64_t handle) {
    if (g_stop != NULL && handle != 0) {
        g_stop(handle);
    }
}
