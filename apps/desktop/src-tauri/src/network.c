#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <winhttp.h>
#include <wchar.h>

// Read the interactive user's settings only. Never execute auto-discovery or PAC.
int xiuer_proxy(wchar_t *server, wchar_t *exceptions, size_t capacity) {
    WINHTTP_CURRENT_USER_IE_PROXY_CONFIG settings = {0};
    if (!WinHttpGetIEProxyConfigForCurrentUser(&settings)) return -1;
    int result = 0;
    const wchar_t *value = settings.lpszProxy;
    const wchar_t *bypass = settings.lpszProxyBypass ? settings.lpszProxyBypass : L"";
    if (settings.lpszAutoConfigUrl && *settings.lpszAutoConfigUrl) {
        result = 2;
    } else if (value && *value) {
        if (wcslen(value) >= capacity || wcslen(bypass) >= capacity) {
            result = 3;
        } else {
            memcpy(server, value, (wcslen(value) + 1) * sizeof(wchar_t));
            memcpy(exceptions, bypass, (wcslen(bypass) + 1) * sizeof(wchar_t));
            result = 1;
        }
    } else if (settings.fAutoDetect) {
        result = 2;
    }
    GlobalFree(settings.lpszProxy);
    GlobalFree(settings.lpszProxyBypass);
    GlobalFree(settings.lpszAutoConfigUrl);
    return result;
}
