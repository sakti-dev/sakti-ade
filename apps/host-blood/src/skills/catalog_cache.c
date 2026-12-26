#include <pthread.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

static pthread_mutex_t catalog_mutex = PTHREAD_MUTEX_INITIALIZER;
static uint8_t catalog_state[1024];
static size_t catalog_state_len;

void sakti_skill_catalog_cache_lock(void) {
    pthread_mutex_lock(&catalog_mutex);
}

void sakti_skill_catalog_cache_unlock(void) {
    pthread_mutex_unlock(&catalog_mutex);
}

uint32_t sakti_skill_catalog_cache_read(uint8_t *out, size_t capacity) {
    if (catalog_state_len > capacity) {
        return 0;
    }
    memcpy(out, catalog_state, catalog_state_len);
    return (uint32_t)catalog_state_len;
}

void sakti_skill_catalog_cache_write(const uint8_t *state, size_t length) {
    memset(catalog_state, 0, sizeof(catalog_state));
    catalog_state_len = 0;
    if (length <= sizeof(catalog_state)) {
        memcpy(catalog_state, state, length);
        catalog_state_len = length;
    }
}
