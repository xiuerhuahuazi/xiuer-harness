#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <ole2.h>
#include <oleacc.h>
#include <UIAutomation.h>
#include <wrl/client.h>
#include <wchar.h>

#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "oleaut32.lib")

using Microsoft::WRL::ComPtr;

// The TaskDialog accessible controls need not have individual HWNDs.
// Search only descendants of the already verified, process-owned popup.
static int inspect(HWND sheet, bool confirm, const WCHAR *expected, const WCHAR *folder) {
    ComPtr<IUIAutomation> ui;
    ComPtr<IUIAutomationElement> root, cancel, accept;
    ComPtr<IUIAutomationCondition> any;
    ComPtr<IUIAutomationElementArray> children;
    if (FAILED(CoCreateInstance(__uuidof(CUIAutomation), nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(ui.GetAddressOf()))))
        return -3;
    if (FAILED(ui->ElementFromHandle(sheet, &root)) || !root || FAILED(ui->CreateTrueCondition(&any)) ||
        FAILED(root->FindAll(TreeScope_Descendants, any.Get(), &children)) || !children)
        return 3;

    int count = 0;
    if (FAILED(children->get_Length(&count)) || !count) return 4;
    const WCHAR *action = folder ? L"保留现状并结束复核" : L"清除会话";
    bool subject = false, path = !folder, file = !folder;
    for (int i = 0; i < count; ++i) {
        ComPtr<IUIAutomationElement> child;
        if (FAILED(children->GetElement(i, &child)) || !child) continue;
        BSTR name = nullptr;
        if (FAILED(child->get_CurrentName(&name)) || !name) continue;
        subject |= wcsstr(name, expected) != nullptr;
        path |= folder && wcsstr(name, folder);
        file |= wcsstr(name, L"README.md") != nullptr;
        CONTROLTYPEID type = 0;
        BOOL enabled = FALSE;
        if (SUCCEEDED(child->get_CurrentControlType(&type)) && type == UIA_ButtonControlTypeId &&
            SUCCEEDED(child->get_CurrentIsEnabled(&enabled)) && enabled) {
            const WCHAR *label = *name == L'&' ? name + 1 : name;
            if (!wcscmp(label, L"取消")) cancel = child;
            if (!wcscmp(label, action)) accept = child;
        }
        SysFreeString(name);
    }
    // Report only the missing check, not the dialog content.
    if (!cancel) return 5;
    if (!accept) return 6;
    if (!subject) return 7;
    if (!path || !file) return 8;

    if (!confirm) {
        BOOL focused = FALSE;
        cancel->get_CurrentHasKeyboardFocus(&focused);
        ComPtr<IUIAutomationLegacyIAccessiblePattern> legacy;
        DWORD state = 0;
        if (SUCCEEDED(cancel->GetCurrentPatternAs(UIA_LegacyIAccessiblePatternId,
                                                  IID_PPV_ARGS(legacy.GetAddressOf()))) &&
            legacy)
            legacy->get_CurrentState(&state);
        if (!focused && !(state & STATE_SYSTEM_DEFAULT)) {
            // Headless desktops may expose neither flag. Exercise the actual
            // default key inside this dialog. Rust requires a cancelled IPC
            // result and rechecks the unchanged file and session on disk.
            return PostMessageW(sheet, WM_KEYDOWN, VK_RETURN, 0x001C0001) ? 1 : -4;
        }
    }
    ComPtr<IUIAutomationInvokePattern> invoke;
    auto button = confirm ? accept : cancel;
    if (FAILED(button->GetCurrentPatternAs(UIA_InvokePatternId, IID_PPV_ARGS(invoke.GetAddressOf()))) ||
        !invoke)
        return 9;
    return SUCCEEDED(invoke->Invoke()) ? 1 : -5;
}

extern "C" int xiuer_test_dialog(HWND parent, int confirm, const char *expected, const char *folder) {
    HWND sheet = GetWindow(parent, GW_ENABLEDPOPUP);
    if (!sheet || sheet == parent) sheet = GetLastActivePopup(parent);
    DWORD pid = 0;
    GetWindowThreadProcessId(sheet, &pid);
    if (pid != GetCurrentProcessId() || sheet == parent || !IsWindowVisible(sheet) ||
        GetWindow(sheet, GW_OWNER) != parent)
        return 0;
    WCHAR title[96];
    if (!GetWindowTextW(sheet, title, ARRAYSIZE(title)) ||
        wcscmp(title, folder ? L"确认已检查当前文件？" : L"清除本机会话？"))
        return 2;
    WCHAR needle[1024], directory[32768];
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, expected, -1, needle, ARRAYSIZE(needle)) ||
        (folder &&
         !MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, folder, -1, directory, ARRAYSIZE(directory))))
        return -2;

    // This is the Rust test worker, never the thread owning the window.
    if (FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) return -1;
    int result = inspect(sheet, confirm != 0, needle, folder ? directory : nullptr);
    CoUninitialize();
    return result;
}
