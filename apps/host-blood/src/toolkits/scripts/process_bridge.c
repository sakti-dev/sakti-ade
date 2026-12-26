#include <stddef.h>
#include <stdint.h>
#include <stdatomic.h>

typedef uint32_t (*Dispatch)(const uint8_t *, size_t, uint8_t *, size_t);
static _Atomic(Dispatch) dispatch;

void sakti_script_process_register(uint64_t address) {
    atomic_store(&dispatch, (Dispatch)(uintptr_t) address);
}

uint32_t sakti_script_process_dispatch(const uint8_t *src, size_t len, uint8_t *out, size_t capacity) {
    Dispatch callback = atomic_load(&dispatch);
    return callback == NULL ? 0 : callback(src, len, out, capacity);
}
