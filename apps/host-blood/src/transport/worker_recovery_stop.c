#include <stdbool.h>
#include <stdatomic.h>
#include <stdint.h>

static atomic_bool stopping;

void sakti_worker_recovery_set_stopping(uint8_t value) {
    atomic_store(&stopping, value != 0);
}

uint8_t sakti_worker_recovery_is_stopping(void) {
    return atomic_load(&stopping);
}
