#include <pthread.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

extern int32_t blood_thread_enter(void);
extern void blood_thread_leave(void);
extern int32_t blood_last_trap_code(void);
extern void sakti_iroh_serve_loop(void);

static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_cond_worker = PTHREAD_COND_INITIALIZER;
static pthread_cond_t g_cond_caller = PTHREAD_COND_INITIALIZER;

static int g_worker_running = 0;
static int g_worker_failed = 0;
static int g_has_request = 0;
static int g_request_done = 0;
static int g_stop = 0;

static const uint8_t *g_req_ptr = NULL;
static size_t g_req_len = 0;
static uint8_t *g_out_ptr = NULL;
static size_t g_out_cap = 0;
static uint32_t g_out_len = 0;
static int32_t g_last_trap = 0;

static void *sakti_router_worker(void *arg) {
    (void)arg;
    if (blood_thread_enter() != 0) {
        pthread_mutex_lock(&g_mu);
        g_worker_running = 0;
        g_worker_failed = 1;
        g_request_done = 1;
        g_out_len = 0;
        pthread_cond_broadcast(&g_cond_caller);
        pthread_mutex_unlock(&g_mu);
        return NULL;
    }

    sakti_iroh_serve_loop();
    int32_t trap = blood_last_trap_code();
    blood_thread_leave();

    pthread_mutex_lock(&g_mu);
    g_worker_running = 0;
    g_last_trap = trap;
    if (g_has_request && !g_request_done) {
        g_out_len = 0;
        g_request_done = 1;
        g_has_request = 0;
        pthread_cond_broadcast(&g_cond_caller);
    }
    pthread_mutex_unlock(&g_mu);
    return NULL;
}

static int ensure_worker_locked(void) {
    if (g_worker_running) {
        return 0;
    }
    if (g_worker_failed) {
        return -1;
    }
    pthread_t tid;
    pthread_attr_t attr;
    if (pthread_attr_init(&attr) != 0) {
        g_worker_failed = 1;
        return -1;
    }
    pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
    g_stop = 0;
    g_worker_running = 1;
    int rc = pthread_create(&tid, &attr, sakti_router_worker, NULL);
    pthread_attr_destroy(&attr);
    if (rc != 0) {
        g_worker_running = 0;
        g_worker_failed = 1;
        return -1;
    }
    return 0;
}

uint32_t sakti_router_queue_call(
    const uint8_t *req_ptr,
    size_t req_len,
    uint8_t *out_ptr,
    size_t out_cap
) {
    pthread_mutex_lock(&g_mu);
    while (g_has_request) {
        pthread_cond_wait(&g_cond_caller, &g_mu);
    }
    if (ensure_worker_locked() != 0) {
        pthread_mutex_unlock(&g_mu);
        return 0;
    }
    g_req_ptr = req_ptr;
    g_req_len = req_len;
    g_out_ptr = out_ptr;
    g_out_cap = out_cap;
    g_out_len = 0;
    g_request_done = 0;
    g_has_request = 1;
    pthread_cond_signal(&g_cond_worker);

    while (!g_request_done) {
        pthread_cond_wait(&g_cond_caller, &g_mu);
    }
    uint32_t len = g_out_len;
    g_req_ptr = NULL;
    g_req_len = 0;
    g_out_ptr = NULL;
    g_out_cap = 0;
    g_request_done = 0;
    g_has_request = 0;
    pthread_cond_broadcast(&g_cond_caller);
    pthread_mutex_unlock(&g_mu);
    return len;
}

int32_t sakti_router_queue_next_len(void) {
    pthread_mutex_lock(&g_mu);
    while (!g_has_request && !g_stop) {
        pthread_cond_wait(&g_cond_worker, &g_mu);
    }
    if (g_stop && !g_has_request) {
        pthread_mutex_unlock(&g_mu);
        return -1;
    }
    if (g_req_len > (size_t)INT32_MAX) {
        g_out_len = 0;
        g_request_done = 1;
        pthread_cond_broadcast(&g_cond_caller);
        pthread_mutex_unlock(&g_mu);
        return 0;
    }
    int32_t len = (int32_t)g_req_len;
    pthread_mutex_unlock(&g_mu);
    return len;
}

uint32_t sakti_router_queue_copy_req(uint8_t *dst_ptr, size_t dst_cap) {
    pthread_mutex_lock(&g_mu);
    size_t n = g_req_len;
    if (!g_has_request || g_req_ptr == NULL || n > dst_cap) {
        pthread_mutex_unlock(&g_mu);
        return 0;
    }
    if (n > 0) {
        memcpy(dst_ptr, g_req_ptr, n);
    }
    pthread_mutex_unlock(&g_mu);
    return (uint32_t)n;
}

void sakti_router_queue_finish(const uint8_t *reply_ptr, size_t reply_len) {
    pthread_mutex_lock(&g_mu);
    if (g_has_request) {
        if (reply_ptr != NULL && g_out_ptr != NULL && reply_len <= g_out_cap && reply_len <= (size_t)UINT32_MAX) {
            if (reply_len > 0) {
                memcpy(g_out_ptr, reply_ptr, reply_len);
            }
            g_out_len = (uint32_t)reply_len;
        } else {
            g_out_len = 0;
        }
        g_request_done = 1;
        pthread_cond_broadcast(&g_cond_caller);
    }
    pthread_mutex_unlock(&g_mu);
}
