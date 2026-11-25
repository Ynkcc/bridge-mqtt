// C ABI bridge to the vendor HIDL 1.0 UIM Remote Client HAL.
// The Rust side owns card discovery and APDU correlation; this shim only
// translates hwbinder calls to/from plain C callbacks.

#include "uim_hidl_shim.h"

#include <atomic>
#include <cstring>
#include <mutex>
#include <string>
#include <thread>

#include <hidl/HidlTransportSupport.h>

#include <vendor/qti/hardware/radio/uim_remote_client/1.0/IUimRemoteServiceClient.h>
#include <vendor/qti/hardware/radio/uim_remote_client/1.0/IUimRemoteServiceClientIndication.h>
#include <vendor/qti/hardware/radio/uim_remote_client/1.0/IUimRemoteServiceClientResponse.h>

namespace qti = vendor::qti::hardware::radio::uim_remote_client::V1_0;
using ::android::hardware::hidl_vec;
using ::android::hardware::Return;

namespace {

struct Handle {
    ::android::sp<qti::IUimRemoteServiceClient> service;
    int32_t slot = 0;
    UimHidlCallbacks callbacks{};
    std::mutex error_lock;
    std::string error;
};

void set_error(Handle *handle, const std::string &message) {
    std::lock_guard<std::mutex> guard(handle->error_lock);
    handle->error = message;
}

class Response final : public qti::IUimRemoteServiceClientResponse {
public:
    Return<void> UimRemoteServiceClientApduResp(
            int32_t token, qti::UimRemoteClientApduRsp status) override {
        (void)token;
        (void)status;
        return Return<void>();
    }

    Return<void> UimRemoteServiceClientEventResp(
            int32_t token, qti::UimRemoteClientEventRsp status) override {
        (void)token;
        (void)status;
        return Return<void>();
    }
};

class Indication final : public qti::IUimRemoteServiceClientIndication {
public:
    explicit Indication(Handle *handle) : handle_(handle) {}

    Return<void> UimRemoteServiceClientApduInd(const hidl_vec<uint8_t> &apdu) override {
        handle_->callbacks.on_apdu(apdu.data(), apdu.size(), handle_->callbacks.cookie);
        return Return<void>();
    }

    Return<void> UimRemoteServiceClientConnectInd() override {
        handle_->callbacks.on_connect(handle_->callbacks.cookie);
        return Return<void>();
    }

    Return<void> UimRemoteServiceClientDisconnectInd() override {
        handle_->callbacks.on_disconnect(handle_->callbacks.cookie);
        return Return<void>();
    }

    Return<void> UimRemoteServiceClientPowerUpInd(
            bool, int32_t, bool, qti::UimRemoteClientVoltageClass) override {
        handle_->callbacks.on_power_up(handle_->callbacks.cookie);
        return Return<void>();
    }

    Return<void> UimRemoteServiceClientPowerDownInd(
            bool, qti::UimRemoteClientPowerDownMode) override {
        return Return<void>();
    }

    Return<void> UimRemoteServiceClientResetInd() override {
        handle_->callbacks.on_reset(handle_->callbacks.cookie);
        return Return<void>();
    }

private:
    Handle *handle_;
};

void configure_threadpool() {
    static std::once_flag once;
    std::call_once(once, [] {
        ::android::hardware::configureRpcThreadpool(4, false);
        std::thread([] { ::android::hardware::joinRpcThreadpool(); }).detach();
    });
}

}  // namespace

extern "C" void *uim_hidl_open(const char *instance, int32_t slot,
                               const UimHidlCallbacks *callbacks) {
    if (callbacks == nullptr || callbacks->on_apdu == nullptr) {
        return nullptr;
    }
    configure_threadpool();

    const char *name = (instance != nullptr && instance[0] != '\0')
                               ? instance
                               : "uimRemoteClient0";
    auto service = qti::IUimRemoteServiceClient::getService(name);
    if (service == nullptr) {
        return nullptr;
    }

    auto *handle = new Handle();
    handle->service = service;
    handle->slot = slot;
    handle->callbacks = *callbacks;

    auto status = service->setCallback(new Response(), new Indication(handle));
    if (!status.isOk()) {
        set_error(handle, status.description().c_str());
        delete handle;
        return nullptr;
    }
    return handle;
}

extern "C" const char *uim_hidl_last_error(void *handle) {
    static thread_local std::string buffer;
    if (handle == nullptr) {
        return "HIDL frontend is not connected";
    }
    auto *state = static_cast<Handle *>(handle);
    {
        std::lock_guard<std::mutex> guard(state->error_lock);
        buffer = state->error;
    }
    return buffer.c_str();
}

extern "C" int32_t uim_hidl_send_event(void *handle, int32_t event,
                                       const uint8_t *atr, size_t atr_len,
                                       int32_t has_transport, int32_t transport,
                                       int32_t has_usage, int32_t usage) {
    if (handle == nullptr) {
        return -1;
    }
    auto *state = static_cast<Handle *>(handle);
    qti::UimRemoteEventReqType request{};
    request.event = static_cast<qti::UimRemoteClientEventStatusType>(event);
    if (atr != nullptr && atr_len > 0) {
        request.atr.resize(atr_len);
        std::memcpy(request.atr.data(), atr, atr_len);
    }
    request.has_transport = has_transport != 0;
    request.transport =
            static_cast<qti::UimRemoteClientTransportType>(transport);
    request.has_usage = has_usage != 0;
    request.usage = static_cast<qti::UimRemoteClientUsageType>(usage);

    auto status = state->service->UimRemoteServiceClientEventReq(state->slot, request);
    if (!status.isOk()) {
        set_error(state, status.description().c_str());
        return -1;
    }
    return 0;
}

extern "C" int32_t uim_hidl_send_apdu_response(void *handle, int32_t status_code,
                                               const uint8_t *response, size_t len) {
    if (handle == nullptr) {
        return -1;
    }
    auto *state = static_cast<Handle *>(handle);
    hidl_vec<uint8_t> payload;
    if (response != nullptr && len > 0) {
        payload.resize(len);
        std::memcpy(payload.data(), response, len);
    }
    auto status = state->service->UimRemoteServiceClientApduReq(
            state->slot,
            static_cast<qti::UimRemoteClientApduStatus>(status_code), payload);
    if (!status.isOk()) {
        set_error(state, status.description().c_str());
        return -1;
    }
    return 0;
}

extern "C" void uim_hidl_close(void *handle) {
    delete static_cast<Handle *>(handle);
}
