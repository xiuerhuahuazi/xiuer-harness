#import <AppKit/AppKit.h>
#import <Security/Security.h>
#include <string.h>

// All operations in this standalone process are bound to a freshly created
// file keychain AND a new service. No request may search a login keychain.
// Compile this file alone. It has no provider or networking code.
static SecKeychainRef scratch;
static NSString *testService;
static NSDictionary *scoped(CFDictionaryRef input, BOOL add) {
    if (scratch == NULL || !testService) abort();
    NSMutableDictionary *d = [(__bridge NSDictionary *)input mutableCopy];
    d[(__bridge id)kSecAttrService] = testService;
    d[(__bridge id)kSecAttrAccount] = @"temporary";
    if (add)
        d[(__bridge id)kSecUseKeychain] = (__bridge id)scratch;
    else
        d[(__bridge id)kSecMatchSearchList] = @[ (__bridge id)scratch ];
    return d;
}
#define SecItemCopyMatching(q, r) SecItemCopyMatching((__bridge CFDictionaryRef)scoped((q), NO), r)
#define SecItemUpdate(q, v) SecItemUpdate((__bridge CFDictionaryRef)scoped((q), NO), v)
#define SecItemAdd(q, r) SecItemAdd((__bridge CFDictionaryRef)scoped((q), YES), r)
#define SecItemDelete(q) SecItemDelete((__bridge CFDictionaryRef)scoped((q), NO))
#import "../apps/desktop/src-tauri/src/vault.m"
#undef SecItemCopyMatching
#undef SecItemUpdate
#undef SecItemAdd
#undef SecItemDelete

static NSView *find(NSView *root, Class cls, NSString *title) {
    if ([root isKindOfClass:cls] && (!title || [[(NSButton *)root title] isEqualToString:title])) return root;
    for (NSView *v in root.subviews) {
        NSView *match = find(v, cls, title);
        if (match) return match;
    }
    return nil;
}
static BOOL prompt(NSString *value, BOOL remove, BOOL accept) {
    __block int tries = 0;
    __block BOOL clicked = NO;
    NSTimer *timer = [NSTimer
        timerWithTimeInterval:0.12
                      repeats:YES
                        block:^(NSTimer *timer) {
                            NSWindow *w = NSApp.modalWindow;
                            if (++tries > 50) {
                                [timer invalidate];
                                [NSApp abortModal];
                                return;
                            }
                            NSButton *cancel = (NSButton *)find(w.contentView, NSButton.class, @"取消");
                            NSButton *submit =
                                (NSButton *)find(w.contentView, NSButton.class, remove ? @"移除" : @"保存");
                            NSSecureTextField *field =
                                (NSSecureTextField *)find(w.contentView, NSSecureTextField.class, nil);
                            if (!cancel || !submit || (!remove && !field)) return;
                            if (!remove) field.stringValue = value;
                            clicked = YES;
                            [timer invalidate];
                            NSButton *chosen = accept ? submit : cancel;
                            [chosen performClick:nil];
                        }];
    [[NSRunLoop mainRunLoop] addTimer:timer forMode:NSModalPanelRunLoopMode];
    int result = xiuer_prompt(NULL, remove);
    [timer invalidate];
    return clicked && result == (accept ? (remove ? 2 : 1) : 0);
}
static BOOL matches(NSString *s) {
    char buf[128] = {};
    BOOL ok = xiuer_read(buf, sizeof buf) == 1 && !strcmp(buf, s.UTF8String);
    memset(buf, 0, sizeof buf);
    return ok;
}
static int run(void) {
    NSString *one = NSUUID.UUID.UUIDString;
    NSString *two = NSUUID.UUID.UUIDString;
    if (xiuer_read(NULL, 0) != 0) return 2;
    if (!prompt(one, NO, NO) || xiuer_read(NULL, 0) != 0) return 3;
    if (!prompt(one, NO, YES) || !matches(one)) return 4;
    if (!prompt(two, NO, YES) || !matches(two) || matches(one)) return 5;
    if (!prompt(nil, YES, NO) || !matches(two)) return 6;
    if (!prompt(nil, YES, YES) || xiuer_read(NULL, 0) != 0) return 7;
    return 0;
}
int main(void) {
    @autoreleasepool {
        if (getenv("CI")) return 1;
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        [NSApp finishLaunching];
        testService = NSUUID.UUID.UUIDString;
        NSString *tmp = [NSTemporaryDirectory() stringByAppendingPathComponent:testService];
        NSFileManager *fm = NSFileManager.defaultManager;
        if (![fm createDirectoryAtPath:tmp
                withIntermediateDirectories:NO
                                 attributes:@{
                                     NSFilePosixPermissions : @0700
                                 }
                                      error:nil])
            return 8;
        NSString *path = [tmp stringByAppendingPathComponent:@"isolated.keychain"];
        NSData *password = [NSUUID.UUID.UUIDString dataUsingEncoding:NSUTF8StringEncoding];
        int rc = 9;
        @try {
            if (SecKeychainCreate(path.fileSystemRepresentation, (UInt32)password.length, password.bytes,
                                  false, NULL, &scratch) == errSecSuccess) {
                rc = run();
            }
        } @finally {
            if (scratch) {
                if (SecKeychainDelete(scratch) != errSecSuccess) rc = 10;
                CFRelease(scratch);
                scratch = NULL;
            }
            if (![fm removeItemAtPath:tmp error:nil] || [fm fileExistsAtPath:tmp]) rc = 11;
        }
        if (!rc)
            puts("PASS  A06 macOS isolated keychain, empty, cancel, save, replace, cancel removal, remove, "
                 "old value inaccessible, scratch removed.");
        return rc;
    }
}
