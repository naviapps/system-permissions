#ifdef NDEBUG
#undef NDEBUG
#endif
#ifdef __APPLE__
#if __has_include(<CSystemPermissions/system_permissions.h>)
#include <CSystemPermissions/system_permissions.h>
#endif
#endif
#ifndef SYSTEM_PERMISSIONS_ABI_VERSION
#include "system_permissions.h"
#endif
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#include <appmodel.h>
#include <wchar.h>
#endif

static void expect(SystemPermissionsResult *result, uint32_t status, const char *text) {
    assert(result != NULL);
    SystemPermissionsResultView view = system_permissions_result_view(result);
    assert(view.status == status && view.data != NULL);
    assert(view.length == strlen(text));
    assert(memcmp(view.data, text, view.length) == 0);
    system_permissions_result_free(result);
}
static SystemPermissionsResult *call(const char *text) {
    return system_permissions_call((const uint8_t *)text, strlen(text));
}
static SystemPermissionsResult *store_call(SystemPermissionsStore *store, const char *text) {
    return system_permissions_store_call(store, (const uint8_t *)text, strlen(text));
}

static char *copy_result(SystemPermissionsResult *result, uint32_t status) {
    assert(result != NULL);
    SystemPermissionsResultView view = system_permissions_result_view(result);
    assert(view.status == status && view.data != NULL);
    char *copy = malloc(view.length + 1);
    assert(copy != NULL);
    memcpy(copy, view.data, view.length);
    copy[view.length] = '\0';
    return copy;
}

struct AsyncObservation {
    bool cancelled;
    unsigned cancellation_checks;
    SystemPermissionsResult *result;
    SystemPermissionsAccessResult *access_result;
    SystemPermissionsRefreshBatch *refresh_batch;
};

static bool async_cancelled(void *context) {
    struct AsyncObservation *observation = context;
    ++observation->cancellation_checks;
    return observation->cancelled;
}

static void async_complete(void *context, SystemPermissionsResult *result) {
    struct AsyncObservation *observation = context;
    assert(observation->result == NULL && result != NULL);
    observation->result = result;
}

static void async_access_complete(void *context, SystemPermissionsAccessResult *result) {
    struct AsyncObservation *observation = context;
    assert(observation->access_result == NULL && result != NULL);
    observation->access_result = result;
}

static void async_refresh_complete(void *context, SystemPermissionsRefreshBatch *batch) {
    struct AsyncObservation *observation = context;
    assert(observation->refresh_batch == NULL && batch != NULL);
    observation->refresh_batch = batch;
}

static void test_cancelled_store_refresh(void) {
    SystemPermissionsStore *store = system_permissions_store_new();
    assert(store != NULL);
    system_permissions_result_free(store_call(store, "{\"op\":\"track\",\"permissions\":[{\"id\":\"camera\"}]}"));

    struct AsyncObservation cancelled = {.cancelled = true};
    assert(!system_permissions_macos_store_refresh_all_async(
        store, &cancelled, async_cancelled, NULL));
    assert(cancelled.cancellation_checks == 0);
    assert(system_permissions_macos_store_refresh_all_async(
        store, &cancelled, async_cancelled, async_refresh_complete));
    assert(cancelled.cancellation_checks == 1);
    expect(store_call(store, "{\"op\":\"admit\",\"permission\":{\"id\":\"camera\"},\"kind\":\"request\"}"),
           0, "{\"token\":1}");
    system_permissions_store_free(store);
    expect(system_permissions_store_complete_refresh(cancelled.refresh_batch, true), 0, "[]");
    expect(system_permissions_store_complete_refresh(NULL, true), 1, "{\"error\":\"invalidBuffer\"}");
}

static void test_async_macos_access(void) {
    static const uint8_t malformed[] = "{}";
    struct AsyncObservation invalid = {0};
    assert(!system_permissions_macos_access_async(
        malformed, sizeof malformed - 1, &invalid, NULL, async_complete));
    assert(!system_permissions_macos_access_async(
        malformed, sizeof malformed - 1, &invalid, async_cancelled, NULL));
    assert(invalid.result == NULL && invalid.cancellation_checks == 0);
    assert(system_permissions_macos_access_async(
        malformed, sizeof malformed - 1, &invalid, async_cancelled, async_complete));
    expect(invalid.result, 1, "{\"error\":\"invalidJson\"}");

    static const uint8_t request[] = "{\"permission\":{\"id\":\"notifications\"},\"request\":true}";
    struct AsyncObservation cancelled = {.cancelled = true};
    assert(system_permissions_macos_access_async(
        request, sizeof request - 1, &cancelled, async_cancelled, async_complete));
    assert(cancelled.cancellation_checks > 0);
    expect(cancelled.result, 0, "{\"kind\":\"supported\",\"value\":\"unknown\"}");

#ifdef __APPLE__
    static const uint8_t wrong_options[] =
        "{\"permission\":{\"id\":\"notifications\"},\"request\":true,"
        "\"options\":{\"kind\":\"photos\",\"photoAccessLevel\":\"addOnly\"}}";
    struct AsyncObservation mismatch = {0};
    assert(system_permissions_macos_access_async(
        wrong_options, sizeof wrong_options - 1, &mismatch, async_cancelled, async_complete));
    expect(mismatch.result, 0, "{\"kind\":\"failed\",\"error\":\"invalidOptions\"}");

    static const uint8_t passive[] =
        "{\"permission\":{\"id\":\"event_posting\"},\"request\":false}";
    struct AsyncObservation status = {0};
    assert(system_permissions_macos_access_async(
        passive, sizeof passive - 1, &status, async_cancelled, async_complete));
    char *observed = copy_result(status.result, 0);
    assert(strcmp(observed, "{\"kind\":\"supported\",\"value\":\"granted\"}") == 0 ||
           strcmp(observed, "{\"kind\":\"supported\",\"value\":\"denied\"}") == 0);
    free(observed);
    system_permissions_result_free(status.result);
#endif
}

static void test_access_result(void) {
    static const uint8_t malformed[] = "{}";
    struct AsyncObservation invalid = {0};
    assert(!system_permissions_macos_access_result_async(
        malformed, sizeof malformed - 1, &invalid, NULL, async_access_complete));
    assert(!system_permissions_macos_access_result_async(
        malformed, sizeof malformed - 1, &invalid, async_cancelled, NULL));
    assert(invalid.access_result == NULL && invalid.cancellation_checks == 0);
    assert(system_permissions_macos_access_result_async(
        malformed, sizeof malformed - 1, &invalid, async_cancelled, async_access_complete));
    assert(invalid.access_result != NULL && invalid.cancellation_checks == 0);
    expect(system_permissions_access_result_json(invalid.access_result), 0,
           "{\"kind\":\"failed\",\"error\":\"apiUnavailable\"}");
    system_permissions_access_result_free(invalid.access_result);

#ifdef __APPLE__
    static const uint8_t invalid_target[] =
        "{\"permission\":{\"id\":\"automation\",\"targetApplication\":\"\"},\"request\":false}";
    struct AsyncObservation bad_target = {0};
    assert(system_permissions_macos_access_result_async(
        invalid_target, sizeof invalid_target - 1, &bad_target, async_cancelled, async_access_complete));
    expect(system_permissions_access_result_json(bad_target.access_result), 0,
           "{\"kind\":\"failed\",\"error\":\"invalidOptions\"}");
    system_permissions_access_result_free(bad_target.access_result);
#endif

    static const uint8_t request[] = "{\"permission\":{\"id\":\"notifications\"},\"request\":true}";
    struct AsyncObservation cancelled = {.cancelled = true};
    assert(system_permissions_macos_access_result_async(
        request, sizeof request - 1, &cancelled, async_cancelled, async_access_complete));
    assert(cancelled.access_result != NULL && cancelled.cancellation_checks > 0);

    SystemPermissionsStore *store = system_permissions_store_new();
    assert(store != NULL);
    system_permissions_result_free(store_call(
        store, "{\"op\":\"track\",\"permissions\":[{\"id\":\"notifications\"},{\"id\":\"microphone\"}]}"));
    expect(store_call(store, "{\"op\":\"admitAllRefreshes\"}"), 0,
           "[{\"index\":0,\"token\":1},{\"index\":1,\"token\":2}]");

    const uint64_t abandoned[] = {2};
    expect(system_permissions_store_complete_access(store, abandoned, 1, NULL), 0, "[]");
    expect(store_call(store, "{\"op\":\"finish\",\"token\":2}"), 0, "{\"finished\":false}");
    expect(store_call(store,
                      "{\"op\":\"apply\",\"updates\":[{\"permission\":{\"id\":\"notifications\"},\"token\":1,"
                      "\"result\":{\"kind\":\"supported\",\"value\":\"denied\"}}],\"cancelled\":false}"),
           0, "{\"changed\":true,\"accepted\":1}");
    expect(store_call(store, "{\"op\":\"admitAllRefreshes\"}"), 0,
           "[{\"index\":0,\"token\":3},{\"index\":1,\"token\":4}]");

    const uint64_t tokens[] = {4, 3};
    const SystemPermissionsAccessResult *const results[] = {NULL, cancelled.access_result};
    expect(system_permissions_store_complete_access(store, tokens, 2, results), 0,
           "[{\"index\":0,\"result\":{\"kind\":\"supported\",\"value\":\"unknown\"}},"
           "{\"index\":1,\"result\":{\"kind\":\"failed\",\"error\":\"apiUnavailable\"}}]");
    system_permissions_store_free(store);

    SystemPermissionsResult *projection = system_permissions_access_result_json(cancelled.access_result);
    system_permissions_access_result_free(cancelled.access_result);
    expect(projection, 0, "{\"kind\":\"supported\",\"value\":\"unknown\"}");
}

static void test_store_work_admission(void) {
    expect(call("{\"op\":\"storeBatchLimit\"}"), 0, "1024");
    SystemPermissionsStore *store = system_permissions_store_new();
    assert(store != NULL);
    SystemPermissionsResult *tracked =
        store_call(store, "{\"op\":\"track\",\"permissions\":[{\"id\":\"camera\"}]}");
    char *before = copy_result(tracked, 0);
    system_permissions_result_free(tracked);
    expect(store_call(store,
                      "{\"op\":\"admit\",\"permission\":{\"id\":\"camera\"},\"kind\":\"request\"}"),
           0, "{\"token\":1}");
    expect(store_call(store, "{\"op\":\"track\",\"permissions\":[[\"microphone\"]]}"), 1,
           "{\"error\":\"invalidJson\"}");
    expect(store_call(store,
                      "{\"op\":\"applyChanges\",\"updates\":[[{\"id\":\"camera\"},1,"
                      "{\"kind\":\"supported\",\"value\":\"denied\"}]],\"cancelled\":false}"),
           1, "{\"error\":\"invalidJson\"}");
    expect(store_call(store, "{\"op\":\"snapshot\"}"), 0, before);
    free(before);

    const char *change =
        "{\"op\":\"applyChanges\",\"updates\":[{\"permission\":{\"id\":\"camera\"},\"token\":1,"
        "\"result\":{\"kind\":\"supported\",\"value\":\"granted\"}}],\"cancelled\":false}";
    expect(store_call(store, change), 0,
           "[{\"index\":0,\"result\":{\"kind\":\"supported\",\"value\":\"granted\"}}]");
    expect(store_call(store, change), 0, "[]");
    expect(store_call(store,
                      "{\"op\":\"admitScoped\",\"permission\":{\"id\":\"camera\"},"
                      "\"options\":{\"kind\":\"photos\",\"photoAccessLevel\":\"addOnly\"},"
                      "\"kind\":\"request\",\"cancelled\":false}"),
           0, "{\"kind\":\"invalidOptions\"}");
    const char *refresh =
        "{\"op\":\"admit\",\"permission\":{\"id\":\"camera\"},\"kind\":\"refresh\"}";
    expect(store_call(store, refresh), 0, "{\"token\":null}");
    expect(store_call(store, "{\"op\":\"finish\",\"token\":1}"), 0, "{\"finished\":true}");
    expect(store_call(store, refresh), 0, "{\"token\":2}");
    expect(store_call(store,
                      "{\"op\":\"applyChanges\",\"updates\":[{\"permission\":{\"id\":\"camera\"},\"token\":1,"
                      "\"result\":{\"kind\":\"supported\",\"value\":\"denied\"}}],\"cancelled\":false}"),
           0, "[]");
    expect(store_call(store, "{\"op\":\"get\",\"permission\":{\"id\":\"camera\"}}"), 0,
           "{\"kind\":\"supported\",\"value\":\"granted\"}");
    system_permissions_store_free(store);
}

static void test_contract(void) {
    assert(system_permissions_abi_version() == SYSTEM_PERMISSIONS_ABI_VERSION);
    test_async_macos_access();
    test_access_result();
    test_cancelled_store_refresh();
    test_store_work_admission();
    SystemPermissionsResultView absent = system_permissions_result_view(NULL);
    assert(absent.status == 1 && absent.data == NULL && absent.length == 0);
    system_permissions_result_free(NULL);
    system_permissions_store_free(NULL);
    expect(system_permissions_call(NULL, 0), 1, "{\"error\":\"invalidBuffer\"}");
    expect(system_permissions_call(NULL, 1024 * 1024 + 1), 1, "{\"error\":\"inputTooLarge\"}");
    const uint8_t invalid_utf8[] = {0xff};
    expect(system_permissions_call(invalid_utf8, sizeof invalid_utf8), 1,
           "{\"error\":\"invalidUtf8\"}");
    expect(call("{}"), 1, "{\"error\":\"invalidJson\"}");
    expect(call("{\"op\":\"admitAccess\",\"platform\":\"macos\",\"request\":true,"
                "\"permission\":{\"id\":\"notifications\"}}"),
           0, "{\"options\":{\"kind\":\"notifications\",\"notificationOptions\":7}}");
    expect(call("{\"op\":\"admitAccess\",\"platform\":\"macos\",\"request\":true,"
                "\"permission\":{\"id\":\"notifications\"},\"options\":{\"kind\":\"none\"}}"),
           0, "{\"options\":{\"kind\":\"none\"}}");
    expect(call("{\"op\":\"validateDescriptor\",\"permission\":{\"id\":\"camera\"}}"), 0,
           "{\"id\":\"camera\"}");
    expect(call("{\"op\":\"admitAccess\",\"platform\":\"macos\",\"request\":true,"
                "\"permission\":{\"id\":\"event_posting\"}}"),
           0, "{\"options\":{\"kind\":\"none\"}}");
    expect(call("{\"op\":\"admitAccess\",\"platform\":\"windows\",\"request\":true,"
                "\"permission\":{\"id\":\"event_posting\"}}"),
           0,
           "{\"result\":{\"kind\":\"unsupported\",\"capability\":{\"supportsStatusCheck\":false,"
           "\"supportsRequest\":false,\"requiresRelaunch\":false}}}");
    static const uint8_t descriptor[] = "{\"id\":\"camera\"}";
    expect(system_permissions_decode_descriptor(descriptor, sizeof descriptor - 1), 0,
           "{\"id\":\"camera\"}");
    expect(system_permissions_decode_descriptor(NULL, 0), 1, "{\"error\":\"invalidJson\"}");
    expect(call("{\"op\":\"validateDescriptor\",\"permission\":[\"camera\"]}"), 1,
           "{\"error\":\"invalidJson\"}");
    expect(call("{\"op\":\"validateDescriptor\",\"permission\":{\"id\":\"camera\",\"id\":"
                "\"microphone\"}}"),
           1, "{\"error\":\"invalidJson\"}");
    expect(call("{\"op\":\"validateSettingsResult\",\"result\":{\"kind\":\"supported\",\"value\":"
                "true}}"),
           0, "{\"kind\":\"supported\",\"value\":true}");
    expect(call("{\"op\":\"validateOptions\",\"permission\":{\"id\":\"notifications\"},\"options\":"
                "{\"kind\":\"notifications\",\"notificationOptions\":18446744073709551615}}"),
           0, "{\"kind\":\"notifications\",\"notificationOptions\":18446744073709551615}");
    expect(call("{\"op\":\"admitAccess\",\"platform\":\"macos\",\"request\":false,"
                "\"permission\":{\"id\":\"notifications\"},"
                "\"options\":{\"kind\":\"notifications\",\"notificationOptions\":18446744073709551615}}"),
           0, "{\"options\":{\"kind\":\"notifications\",\"notificationOptions\":18446744073709551615}}");
    expect(call("{\"op\":\"validateOptions\",\"permission\":{\"id\":\"camera\"},"
                "\"options\":{\"kind\":\"notifications\",\"notificationOptions\":5}}"),
           1, "{\"error\":\"invalidOptions\"}");
    expect(call("{\"op\":\"admitSettings\",\"platform\":\"macos\",\"permission\":{\"id\":\"camera\"},"
                "\"options\":{\"kind\":\"photos\",\"photoAccessLevel\":\"addOnly\"}}"),
           0, "{\"result\":{\"kind\":\"failed\",\"error\":\"invalidOptions\"}}");

    SystemPermissionsStore *changed = system_permissions_store_new();
    SystemPermissionsResult *prior = store_call(
        changed, "{\"op\":\"track\",\"permissions\":[{\"id\":\"camera\"},{\"id\":\"camera\"}]}");
    char *before = copy_result(prior, 0);
    expect(store_call(changed, "{\"op\":\"begin\",\"permission\":{\"id\":\"camera\"}}"), 0,
           "{\"token\":1}");
    expect(store_call(
               changed,
               "{\"op\":\"apply\",\"updates\":[{\"permission\":{\"id\":\"camera\"},\"token\":1,"
               "\"result\":{\"kind\":\"supported\",\"value\":\"granted\"}}],\"cancelled\":false}"),
           0, "{\"changed\":true,\"accepted\":1}");
    system_permissions_store_free(changed);
    char *after = copy_result(prior, 0);
    assert(strcmp(before, after) == 0);
    free(before);
    free(after);
    system_permissions_result_free(prior);

    SystemPermissionsStore *first = system_permissions_store_new();
    SystemPermissionsStore *second = system_permissions_store_new();
    assert(first != NULL && second != NULL && first != second);
    const char *track = "{\"op\":\"track\",\"permissions\":[{\"id\":\"camera\"}]}";
    SystemPermissionsResult *tracked = store_call(first, track);
    SystemPermissionsResultView tracked_view = system_permissions_result_view(tracked);
    assert(tracked_view.status == 0 && tracked_view.data != NULL);
    uint8_t *copy = malloc(tracked_view.length);
    assert(copy != NULL);
    memcpy(copy, tracked_view.data, tracked_view.length);
    expect(store_call(first,
                      "{\"op\":\"admit\",\"permission\":{\"id\":\"camera\"},\"kind\":\"refresh\"}"),
           0, "{\"token\":1}");
    expect(store_call(second, "{\"op\":\"get\",\"permission\":{\"id\":\"camera\"}}"), 0, "null");
    expect(store_call(
               first,
               "{\"op\":\"apply\",\"updates\":[{\"permission\":{\"id\":\"camera\"},\"token\":1,"
               "\"result\":{\"kind\":\"supported\",\"value\":\"granted\"}}],\"cancelled\":true}"),
           0, "{\"changed\":false,\"accepted\":0}");
    expect(store_call(first, "{\"op\":\"get\",\"permission\":{\"id\":\"camera\"}}"), 0,
           "{\"kind\":\"supported\",\"value\":\"unknown\"}");
    const uint64_t unfinished[] = {1, 0};
    expect(system_permissions_store_finish_many(first, unfinished, 2), 1,
           "{\"error\":\"invalidToken\"}");
    expect(system_permissions_store_finish_many(first, NULL, 1), 1,
           "{\"error\":\"invalidBuffer\"}");
    expect(system_permissions_store_finish_many(first, NULL, 1025), 1,
           "{\"error\":\"limitExceeded\"}");
    expect(system_permissions_store_finish_many(first, NULL, 0), 0, "0");
    const uint64_t complete[] = {UINT64_MAX, 1, 1};
    expect(system_permissions_store_finish_many(first, complete, 3), 0, "1");
    expect(store_call(first, "{\"op\":\"finish\",\"token\":1}"), 0, "{\"finished\":false}");
    expect(store_call(first, "{\"op\":\"admitAllRefreshes\"}"), 0,
           "[{\"index\":0,\"token\":2}]");
    const uint64_t batch[] = {2};
    const uint8_t observations[] = "[{\"kind\":\"supported\",\"value\":\"denied\"}]";
    expect(system_permissions_store_complete(first, batch, 1, observations,
                                             sizeof observations - 1),
           0, "[{\"index\":0,\"result\":{\"kind\":\"supported\",\"value\":\"denied\"}}]");
    expect(store_call(first, "{\"op\":\"finish\",\"token\":2}"), 0, "{\"finished\":false}");
    // Owned result views remain live across subsequent calls and store destruction.
    system_permissions_store_free(first);
    system_permissions_store_free(second);
    SystemPermissionsResultView after_release = system_permissions_result_view(tracked);
    assert(after_release.status == tracked_view.status && after_release.length == tracked_view.length);
    assert(memcmp(copy, after_release.data, after_release.length) == 0);
    system_permissions_result_free(tracked);
    free(copy);
    expect(store_call(NULL, "{\"op\":\"snapshot\"}"), 1, "{\"error\":\"invalidBuffer\"}");
    expect(call("{\"op\":\"allowsAccess\",\"status\":\"unknown\"}"), 0, "false");
    puts("C ownership, buffer boundaries and independent stores passed.");
}

#ifdef _WIN32
static SystemPermissionsResult *camera_status(void) {
    return call("{\"op\":\"windowsStatus\",\"permission\":{\"id\":\"camera\"},"
                "\"options\":{\"kind\":\"none\"}}");
}

static void test_desktop_admission(void) {
    expect(call("{\"op\":\"windowsRequest\",\"permission\":{\"id\":\"camera\"},\"options\":{"
                "\"kind\":\"none\"}}"),
           0,
           "{\"result\":{\"kind\":\"unsupported\",\"capability\":{\"supportsStatusCheck\":true,"
           "\"supportsRequest\":false,\"systemSettingsUrl\":\"ms-settings:privacy-webcam\","
           "\"requiresRelaunch\":false}}}");
    expect(call("{\"op\":\"admitSettings\",\"platform\":\"windows\",\"permission\":{\"id\":"
                "\"camera\"}}"),
           0,
           "{\"capability\":{\"supportsStatusCheck\":true,\"supportsRequest\":false,"
           "\"systemSettingsUrl\":\"ms-settings:privacy-webcam\",\"requiresRelaunch\":false}}");
}

static void test_unpacked_desktop(void) {
    UINT32 length = 0;
    assert(GetCurrentPackageFullName(&length, NULL) == APPMODEL_ERROR_NO_PACKAGE);
    expect(camera_status(), 0, "{\"kind\":\"failed\",\"error\":\"apiUnavailable\"}");
    puts("Unpackaged desktop status, unsupported direct consent, and Settings admission passed.");
}

static void test_packaged_desktop(const wchar_t *expected) {
    wchar_t full_name[PACKAGE_FULL_NAME_MAX_LENGTH + 1];
    UINT32 length = PACKAGE_FULL_NAME_MAX_LENGTH + 1;
    assert(GetCurrentPackageFullName(&length, full_name) == ERROR_SUCCESS);
    assert(wcscmp(expected, full_name) == 0);

    SystemPermissionsResult *status = camera_status();
    char *result = copy_result(status, 0);
    assert(strcmp(result, "{\"kind\":\"failed\",\"error\":\"apiUnavailable\"}") == 0 ||
           strcmp(result, "{\"kind\":\"supported\",\"value\":\"granted\"}") == 0 ||
           strcmp(result, "{\"kind\":\"supported\",\"value\":\"denied\"}") == 0 ||
           strcmp(result, "{\"kind\":\"supported\",\"value\":\"restricted\"}") == 0 ||
           strcmp(result, "{\"kind\":\"supported\",\"value\":\"notDetermined\"}") == 0 ||
           strcmp(result, "{\"kind\":\"supported\",\"value\":\"unknown\"}") == 0);
    printf("MSIX desktop identity, unsupported direct consent, and Settings admission passed. "
           "Camera: %s\n",
           result);
    free(result);
    system_permissions_result_free(status);
}

int wmain(int argc, wchar_t **argv) {
    assert(argc == 1 || argc == 2);
    test_contract();
    test_desktop_admission();
    if (argc == 2) {
        test_packaged_desktop(argv[1]);
    } else {
        test_unpacked_desktop();
    }
    return 0;
}
#else
int main(void) {
    test_contract();
    return 0;
}
#endif
