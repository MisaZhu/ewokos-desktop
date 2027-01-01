/* vk_loader_shim.c — Minimal musl Vulkan loader shim for Unkernel (kwvk).
 *
 * Unkernel's browser WebGPU renderer is exposed to the guest over vsock:2:1018
 * via the kwvk ICD (/usr/lib/kw/libvulkan_kw.so). Alpine/ewokos guests that
 * run dynamic musl Vulkan clients (such as desk-sokol3d-gpu / wgpu-hal) load
 * "libvulkan.so.1" and resolve vkGetInstanceProcAddr; this lightweight shim
 * forwards directly to the musl-built kwvk ICD without requiring the full
 * Khronos Vulkan-Loader package.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef void* VkInstance;
typedef int32_t VkResult;
typedef void (*PFN_vkVoidFunction)(void);
typedef PFN_vkVoidFunction (*pfn_icd_gipa)(VkInstance, const char*);
typedef VkResult (*pfn_icd_neg)(uint32_t*);

enum { SHIM_VK_SUCCESS = 0 };

static pthread_once_t g_once = PTHREAD_ONCE_INIT;
static pfn_icd_gipa g_icd_gipa = NULL;

static void init_icd(void) {
    const char* paths[] = {
        getenv("KWVK_ICD_SO"),
        "/usr/lib/libvulkan_kw.so",
        "/usr/local/lib/libvulkan_kw.so",
        "/usr/lib/kw/libvulkan_kw.so",
        NULL
    };
    void* h = NULL;
    for (int i = 0; i < 4 && !h; ++i) {
        if (paths[i] && paths[i][0]) {
            h = dlopen(paths[i], RTLD_NOW | RTLD_LOCAL);
        }
    }
    if (!h) return;
    pfn_icd_neg neg = (pfn_icd_neg)dlsym(h, "vk_icdNegotiateLoaderICDInterfaceVersion");
    if (neg) {
        uint32_t v = 5u;
        neg(&v);
    }
    g_icd_gipa = (pfn_icd_gipa)dlsym(h, "vk_icdGetInstanceProcAddr");
}

static VkResult shim_EnumerateInstanceLayerProperties(uint32_t* pPropertyCount, void* pProperties) {
    (void)pProperties;
    if (pPropertyCount) *pPropertyCount = 0u;
    return SHIM_VK_SUCCESS;
}

__attribute__((visibility("default")))
PFN_vkVoidFunction vkGetInstanceProcAddr(VkInstance instance, const char* pName) {
    pthread_once(&g_once, init_icd);
    if (!pName) return NULL;
    if (strcmp(pName, "vkGetInstanceProcAddr") == 0) {
        return (PFN_vkVoidFunction)vkGetInstanceProcAddr;
    }
    if (strcmp(pName, "vkEnumerateInstanceLayerProperties") == 0) {
        return (PFN_vkVoidFunction)shim_EnumerateInstanceLayerProperties;
    }
    if (!g_icd_gipa) return NULL;
    return g_icd_gipa(instance, pName);
}
