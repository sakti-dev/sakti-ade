#include <errno.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#ifdef __APPLE__
#include <sys/clonefile.h>
#include <sys/mount.h>
#include <sys/param.h>

static char *dup_cstr(const uint8_t *ptr, size_t len) {
    if (ptr == NULL || len == 0) {
        return NULL;
    }
    char *buf = (char *)malloc(len + 1);
    if (buf == NULL) {
        return NULL;
    }
    memcpy(buf, ptr, len);
    buf[len] = '\0';
    return buf;
}

// Returns 1 on macOS where `clonefile(2)` is available.
int32_t sk_wl_apfs_probe(void) {
    return 1;
}

// Returns 1 when `path` resides on an APFS volume.
int32_t sk_wl_apfs_probe_dir(const uint8_t *ptr, size_t len) {
    char *path = dup_cstr(ptr, len);
    if (path == NULL) {
        return 0;
    }
    struct statfs st;
    int rc = statfs(path, &st);
    free(path);
    if (rc != 0) {
        return 0;
    }
    return (strcmp(st.f_fstypename, "apfs") == 0) ? 1 : 0;
}

// Copy-on-write clone `src` to non-existent `dst` via APFS `clonefile(2)`.
// Returns 0 on success, or negative errno on failure.
int32_t sk_wl_apfs_clone(
    const uint8_t *src_ptr,
    size_t src_len,
    const uint8_t *dst_ptr,
    size_t dst_len
) {
    char *src = dup_cstr(src_ptr, src_len);
    char *dst = dup_cstr(dst_ptr, dst_len);
    if (src == NULL || dst == NULL) {
        free(src);
        free(dst);
        return -EINVAL;
    }
    int rc = clonefile(src, dst, 0);
    int saved = errno;
    free(src);
    free(dst);
    return (rc == 0) ? 0 : -saved;
}

#else

int32_t sk_wl_apfs_probe(void) {
    return 0;
}

int32_t sk_wl_apfs_probe_dir(const uint8_t *ptr, size_t len) {
    (void)ptr;
    (void)len;
    return 0;
}

int32_t sk_wl_apfs_clone(
    const uint8_t *src_ptr,
    size_t src_len,
    const uint8_t *dst_ptr,
    size_t dst_len
) {
    (void)src_ptr;
    (void)src_len;
    (void)dst_ptr;
    (void)dst_len;
    return -ENOSYS;
}

#endif
