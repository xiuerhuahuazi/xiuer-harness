#import <AppKit/AppKit.h>
#import <Security/Security.h>

static NSDictionary *query(void) {
    return @{(__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
             (__bridge id)kSecAttrService: @"io.github.xiuerhuahuazi.harness.openai",
             (__bridge id)kSecAttrAccount: @"OpenAI API"};
}

int xiuer_read(char *out, size_t capacity) {
    @autoreleasepool {
        NSMutableDictionary *match = [query() mutableCopy];
        if (out) match[(__bridge id)kSecReturnData] = @YES;
        CFTypeRef result = NULL;
        OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)match, out ? &result : NULL);
        if (status == errSecItemNotFound) return 0;
        if (status != errSecSuccess) return -1;
        if (out) {
            NSData *value = CFBridgingRelease(result);
            if (value.length == 0 || value.length >= capacity) return -1;
            [value getBytes:out length:value.length];
            out[value.length] = 0;
        }
        return 1;
    }
}

int xiuer_prompt(void *parent, int removeKey) {
    @autoreleasepool {
        NSAlert *alert = [[NSAlert alloc] init];
        alert.messageText = removeKey ? @"移除 OpenAI API 密钥？" : @"保存 OpenAI API 密钥";
        alert.informativeText = removeKey ? @"将从本机钥匙串移除密钥。已有会话会保留。" :
            @"仅保存在本机钥匙串。保存不会发起模型请求。";
        [alert addButtonWithTitle:@"取消"];
        [alert addButtonWithTitle:removeKey ? @"移除" : @"保存"];
        NSSecureTextField *field = nil;
        if (!removeKey) {
            field = [[NSSecureTextField alloc] initWithFrame:NSMakeRect(0, 0, 320, 26)];
            field.placeholderString = @"OpenAI API Key";
            alert.accessoryView = field;
            alert.window.initialFirstResponder = field;
        }
        if (parent) [(__bridge NSWindow *)parent makeKeyAndOrderFront:nil];
        if ([alert runModal] != NSAlertSecondButtonReturn) return 0;
        if (removeKey) {
            OSStatus status = SecItemDelete((__bridge CFDictionaryRef)query());
            return (status == errSecSuccess || status == errSecItemNotFound) ? 2 : -1;
        }
        NSData *data = [field.stringValue dataUsingEncoding:NSUTF8StringEncoding];
        field.stringValue = @"";
        if (!data.length || data.length >= 1024) return -1;
        const unsigned char *bytes = data.bytes;
        for (NSUInteger i = 0; i < data.length; i++) {
            if (bytes[i] < 33 || bytes[i] > 126) return -1;
        }
        NSDictionary *changes = @{(__bridge id)kSecValueData: data};
        NSMutableDictionary *item = [query() mutableCopy];
        [item addEntriesFromDictionary:changes];
        OSStatus status = SecItemAdd((__bridge CFDictionaryRef)item, NULL);
        if (status == errSecDuplicateItem) {
            status = SecItemUpdate((__bridge CFDictionaryRef)query(), (__bridge CFDictionaryRef)changes);
        }
        return status == errSecSuccess ? 1 : -1;
    }
}
