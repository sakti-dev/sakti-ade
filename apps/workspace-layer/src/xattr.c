#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#ifdef __linux__
#include <sys/xattr.h>
#endif

// Returns 1 when `path` has `user.overlay.opaque` set to "y", 0 otherwise.
int32_t sk_wl_is_opaque_dir(const uint8_t *ptr, size_t len) {
#ifdef __linux__
    if (ptr == NULL || len == 0) {
        return 0;
    }
    char stack_buf[4096];
    char *path = stack_buf;
    int heap = 0;
    if (len >= sizeof(stack_buf)) {
        path = (char *)malloc(len + 1);
        if (path == NULL) {
            return 0;
        }
        heap = 1;
    }
    memcpy(path, ptr, len);
    path[len] = '\0';

    char val[8];
    ssize_t n = lgetxattr(path, "user.overlay.opaque", val, sizeof(val));
    if (heap) {
        free(path);
    }
    return (n == 1 && val[0] == 'y') ? 1 : 0;
#else
    (void)ptr;
    (void)len;
    return 0;
#endif
}
