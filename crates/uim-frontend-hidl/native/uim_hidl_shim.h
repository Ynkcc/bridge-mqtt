#ifndef UIM_HIDL_SHIM_H
#define UIM_HIDL_SHIM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct UimHidlCallbacks {
    void (*on_apdu)(const uint8_t *apdu, size_t len, void *cookie);
    void (*on_connect)(void *cookie);
    void (*on_disconnect)(void *cookie);
    void (*on_power_up)(void *cookie);
    void (*on_reset)(void *cookie);
    void *cookie;
} UimHidlCallbacks;

void *uim_hidl_open(const char *instance, int32_t slot,
                    const UimHidlCallbacks *callbacks);
const char *uim_hidl_last_error(void *handle);
int32_t uim_hidl_send_event(void *handle, int32_t event,
                            const uint8_t *atr, size_t atr_len,
                            int32_t has_transport, int32_t transport,
                            int32_t has_usage, int32_t usage);
int32_t uim_hidl_send_apdu_response(void *handle, int32_t status,
                                    const uint8_t *response, size_t len);
void uim_hidl_close(void *handle);

#ifdef __cplusplus
}
#endif

#endif  // UIM_HIDL_SHIM_H
