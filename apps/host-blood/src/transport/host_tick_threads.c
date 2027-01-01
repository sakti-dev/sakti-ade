#include <dlfcn.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <time.h>

extern int32_t sakti_iroh_plan_tick(uint8_t recover);

typedef int32_t (*FnThreadEnter)(void);
typedef void (*FnThreadLeave)(void);

static atomic_bool g_tick_stop = false;
static atomic_bool g_tick_started = false;
static pthread_t g_threads[4];

static void tick_sleep_ms(long ms) {
    struct timespec ts;
    ts.tv_sec = ms / 1000;
    ts.tv_nsec = (ms % 1000) * 1000000L;
    nanosleep(&ts, NULL);
}

static void *tick_loop(void *arg) {
    uintptr_t mode = (uintptr_t)arg;
    FnThreadEnter enter = (FnThreadEnter)dlsym(RTLD_DEFAULT, "blood_thread_enter");
    FnThreadLeave leave = (FnThreadLeave)dlsym(RTLD_DEFAULT, "blood_thread_leave");
    if (enter != NULL && enter() != 0) {
        return NULL;
    }
    while (!atomic_load(&g_tick_stop)) {
        int32_t worked = 0;
        if (mode == 0) {
            worked = sakti_iroh_plan_tick(0);
        } else if (mode == 1 || mode == 2) {
            worked = sakti_iroh_plan_tick(2);
        } else {
            int32_t a = sakti_iroh_plan_tick(3);
            int32_t b = sakti_iroh_plan_tick(5);
            worked = (a > 0 || b > 0) ? 1 : 0;
        }
        if (worked <= 0 && !atomic_load(&g_tick_stop)) {
            tick_sleep_ms((mode == 1 || mode == 2) ? 25 : 50);
        }
    }
    if (leave != NULL) {
        leave();
    }
    return NULL;
}

int32_t sakti_host_ticks_start(void) {
    bool expected = false;
    if (!atomic_compare_exchange_strong(&g_tick_started, &expected, true)) {
        return 0;
    }
    atomic_store(&g_tick_stop, false);
    for (uintptr_t i = 0; i < 4; i++) {
        if (pthread_create(&g_threads[i], NULL, tick_loop, (void *)i) != 0) {
            atomic_store(&g_tick_stop, true);
            for (uintptr_t j = 0; j < i; j++) {
                pthread_join(g_threads[j], NULL);
            }
            atomic_store(&g_tick_started, false);
            return -1;
        }
    }
    return 0;
}

void sakti_host_ticks_stop(void) {
    bool expected = true;
    if (!atomic_compare_exchange_strong(&g_tick_started, &expected, false)) {
        return;
    }
    atomic_store(&g_tick_stop, true);
    for (uintptr_t i = 0; i < 4; i++) {
        pthread_join(g_threads[i], NULL);
    }
}
