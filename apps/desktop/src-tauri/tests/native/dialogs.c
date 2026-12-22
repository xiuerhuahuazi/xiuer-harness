#define WIN32_LEAN_AND_MEAN
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#include <windows.h>
#include <commctrl.h>
#include <wchar.h>

// rfd 0.15.4 uses TaskDialogIndirect with two custom buttons. Check their
// labels and default action before posting a command to the owned dialog.
typedef struct {
    WCHAR expected[1024], folder[32768];
    BOOL found;
} Details;

static BOOL CALLBACK check_content(HWND child, LPARAM data) {
    Details *d = (Details *)data;
    WCHAR text[34000];
    if (GetWindowTextW(child, text, ARRAYSIZE(text)) && wcsstr(text, d->expected) &&
        (!d->folder[0] || (wcsstr(text, d->folder) && wcsstr(text, L"README.md")))) {
        d->found = TRUE;
        return FALSE;
    }
    return TRUE;
}

static BOOL label(HWND w, const WCHAR *expected) {
    WCHAR text[96];
    return GetWindowTextW(w, text, ARRAYSIZE(text)) && !wcscmp(text, expected);
}

int xiuer_test_dialog(HWND parent, int confirm, const char *expected, const char *folder) {
    HWND sheet = GetWindow(parent, GW_ENABLEDPOPUP);
    if (sheet == parent || !sheet) sheet = GetLastActivePopup(parent);
    DWORD pid = 0;
    GetWindowThreadProcessId(sheet, &pid);
    if (pid != GetCurrentProcessId() || sheet == parent || !IsWindowVisible(sheet) ||
        GetWindow(sheet, GW_OWNER) != parent)
        return 0;
    if (!label(sheet, folder ? L"确认已检查当前文件？" : L"清除本机会话？")) return 2;

    HWND cancel = GetDlgItem(sheet, 1000), ok = GetDlgItem(sheet, 1001);
    if (!IsWindowEnabled(cancel) || !IsWindowEnabled(ok) || !label(cancel, L"取消") ||
        !label(ok, folder ? L"保留现状并结束复核" : L"清除会话"))
        return 3;

    Details d = {0};
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, expected, -1, d.expected, ARRAYSIZE(d.expected)))
        return -2;
    if (folder &&
        !MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, folder, -1, d.folder, ARRAYSIZE(d.folder)))
        return -2;
    EnumChildWindows(sheet, check_content, (LPARAM)&d);
    if (!d.found) return 4;

    LRESULT def = SendMessageW(sheet, DM_GETDEFID, 0, 0);
    BOOL safe = HIWORD(def) == DC_HASDEFID ? LOWORD(def) == 1000
                                           : (GetWindowLongPtrW(cancel, GWL_STYLE) & BS_TYPEMASK) == BS_DEFPUSHBUTTON;
    if (!PostMessageW(sheet, TDM_CLICK_BUTTON, confirm && safe ? 1001 : 1000, 0)) return -3;
    return safe ? 1 : -1;
}
