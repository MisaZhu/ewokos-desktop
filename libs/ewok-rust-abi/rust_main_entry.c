/* rust_main_entry.c — Generic standalone native Rust entry point for EwokOS
 * and POSIX/Linux (Unkernel). Zero dependency on NSH or Zygote.
 *
 * Every standalone Rust application (CLI, background daemon/service, or
 * self-drawn GUI using `ewok-desk`) links this single entry shim and exports:
 *
 *     int32_t ewok_rust_main(int32_t argc, const char* const* argv);
 *
 * On EwokOS AArch64:
 *   1. Stores `(argc, argv)` for `ewok_rt::args()`.
 *   2. Initializes the unified `TPIDR_EL0` TLS block so C `emutls` and Rust
 *      `thread_local!` coexist cleanly.
 *   3. Switches to a dedicated 1 MiB stack with a `PROT_NONE` guard page
 *      (protects 4 KB-page boards where the default main stack is 128 KB).
 *   4. Invokes `ewok_rust_main(argc, argv)`.
 */
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>

#if defined(__ewokos__)
#include <sys/mman.h>
#endif

extern int32_t ewok_rust_main(int32_t argc, const char* const* argv);

static int32_t g_ewok_rust_argc = 0;
static const char* const* g_ewok_rust_argv = NULL;

int32_t ewok_rust_argc(void) {
    return g_ewok_rust_argc;
}

const char* const* ewok_rust_argv(void) {
    return g_ewok_rust_argv;
}

#if defined(__ewokos__)
extern void ewok_tls_init_current_thread(void);
extern void ewok_set_main_stack_bounds(void* base, size_t size);

#define EWOK_RUST_MAIN_STACK_BYTES (1024u * 1024u)

#if defined(__aarch64__)
extern int32_t ewok_rust_call_on_stack(int32_t argc, const char* const* argv,
                                       uintptr_t new_sp,
                                       int32_t (*fn)(int32_t, const char* const*));
__asm__(
    ".text\n"
    ".align 2\n"
    ".global ewok_rust_call_on_stack\n"
    ".type ewok_rust_call_on_stack, %function\n"
    "ewok_rust_call_on_stack:\n"
    "    stp x29, x30, [sp, #-32]!\n"
    "    str x19, [sp, #16]\n"
    "    mov x29, sp\n"
    "    mov x19, sp\n"
    "    mov sp, x2\n"
    "    blr x3\n"
    "    mov sp, x19\n"
    "    ldr x19, [sp, #16]\n"
    "    ldp x29, x30, [sp], #32\n"
    "    ret\n"
    ".size ewok_rust_call_on_stack, .-ewok_rust_call_on_stack\n"
);

static int32_t run_on_large_stack(int32_t argc, const char* const* argv) {
    int pg = getpagesize();
    size_t guard = (pg > 0) ? (size_t)pg : 4096u;
    size_t map_len = guard + EWOK_RUST_MAIN_STACK_BYTES;
    void* mapped = mmap(NULL, map_len, PROT_READ | PROT_WRITE,
                        MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (mapped != MAP_FAILED && mapped != NULL) {
        (void)mprotect(mapped, guard, PROT_NONE);
        uintptr_t usable_base = (uintptr_t)mapped + guard;
        uintptr_t top = (usable_base + EWOK_RUST_MAIN_STACK_BYTES) & ~(uintptr_t)15u;
        ewok_set_main_stack_bounds((void*)usable_base, EWOK_RUST_MAIN_STACK_BYTES);
        int32_t rc = ewok_rust_call_on_stack(argc, argv, top, ewok_rust_main);
        ewok_set_main_stack_bounds(NULL, 0);
        (void)munmap(mapped, map_len);
        return rc;
    }

    void* heap_stk = malloc(EWOK_RUST_MAIN_STACK_BYTES);
    if (heap_stk != NULL) {
        uintptr_t usable_base = (uintptr_t)heap_stk;
        uintptr_t top = (usable_base + EWOK_RUST_MAIN_STACK_BYTES) & ~(uintptr_t)15u;
        ewok_set_main_stack_bounds((void*)usable_base, EWOK_RUST_MAIN_STACK_BYTES);
        int32_t rc = ewok_rust_call_on_stack(argc, argv, top, ewok_rust_main);
        ewok_set_main_stack_bounds(NULL, 0);
        free(heap_stk);
        return rc;
    }

    return ewok_rust_main(argc, argv);
}
#else
static int32_t run_on_large_stack(int32_t argc, const char* const* argv) {
    return ewok_rust_main(argc, argv);
}
#endif
#endif /* __ewokos__ */

int main(int argc, char** argv) {
    g_ewok_rust_argc = (int32_t)argc;
    g_ewok_rust_argv = (const char* const*)argv;
#if defined(__ewokos__)
    ewok_tls_init_current_thread();
    return (int)run_on_large_stack((int32_t)argc, (const char* const*)argv);
#else
    return (int)ewok_rust_main((int32_t)argc, (const char* const*)argv);
#endif
}
