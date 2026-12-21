#include <windows.h>
#include <wincred.h>

static WCHAR target[] = L"io.github.xiuerhuahuazi.harness.openai";
static WCHAR account[] = L"OpenAI API";

int xiuer_read(char *out, size_t capacity) {
    PCREDENTIALW entry = NULL;
    if (!CredReadW(target, CRED_TYPE_GENERIC, 0, &entry))
        return GetLastError() == ERROR_NOT_FOUND ? 0 : -1;
    DWORD n = entry->CredentialBlobSize;
    int result = n > 0 && (!out || n < capacity) ? 1 : -1;
    if (out && result == 1) {
        memcpy(out, entry->CredentialBlob, n);
        out[n] = 0;
    }
    if (n) SecureZeroMemory(entry->CredentialBlob, n);
    CredFree(entry);
    return result;
}

int xiuer_prompt(void *parent, int removeKey) {
    HWND owner = (HWND)parent;
    if (removeKey) {
        if (MessageBoxW(owner, L"将从本机凭据管理器移除密钥。已有会话会保留。",
                        L"移除 OpenAI API 密钥？", MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING) != IDOK) return 0;
        return (CredDeleteW(target, CRED_TYPE_GENERIC, 0) || GetLastError() == ERROR_NOT_FOUND) ? 2 : -1;
    }
    CREDUI_INFOW info = {0};
    info.cbSize = sizeof(info);
    info.hwndParent = owner;
    info.pszCaptionText = L"保存 OpenAI API 密钥";
    info.pszMessageText = L"请在密码栏输入 API 密钥。仅保存在本机凭据管理器，保存不会发起模型请求。";
    WCHAR user[CREDUI_MAX_USERNAME_LENGTH + 1] = L"OpenAI API";
    WCHAR secret[CREDUI_MAX_PASSWORD_LENGTH + 1] = {0};
    BOOL save = FALSE;
    DWORD status = CredUIPromptForCredentialsW(&info, target, NULL, 0, user, ARRAYSIZE(user),
        secret, ARRAYSIZE(secret), &save, CREDUI_FLAGS_GENERIC_CREDENTIALS | CREDUI_FLAGS_ALWAYS_SHOW_UI |
        CREDUI_FLAGS_DO_NOT_PERSIST | CREDUI_FLAGS_KEEP_USERNAME);
    int result = status == ERROR_CANCELLED ? 0 : -1;
    if (status == NO_ERROR) {
        size_t n = wcslen(secret);
        if (n == 0 || n >= CREDUI_MAX_PASSWORD_LENGTH || n >= 1024) goto done;
        // The application's generic credential blob holds ASCII, independent of system locale.
        BYTE *bytes = (BYTE *)secret;
        for (size_t i = 0; i < n; i++) {
            if (secret[i] < 33 || secret[i] > 126) goto done;
            bytes[i] = (BYTE)secret[i];
        }
        CREDENTIALW entry = {0};
        entry.Type = CRED_TYPE_GENERIC;
        entry.TargetName = target;
        entry.UserName = account;
        entry.CredentialBlob = bytes;
        entry.CredentialBlobSize = (DWORD)n;
        entry.Persist = CRED_PERSIST_LOCAL_MACHINE;
        if (CredWriteW(&entry, 0)) result = 1;
    }
done:
    SecureZeroMemory(secret, sizeof(secret));
    return result;
}
