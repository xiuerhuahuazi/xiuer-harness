#import <Foundation/Foundation.h>
#import <SystemConfiguration/SystemConfiguration.h>

// Read the active HTTPS proxy without changing network services or evaluating scripts.
int xiuer_proxy(unichar *server, unichar *exceptions, size_t capacity) {
    @autoreleasepool {
        NSDictionary *settings = CFBridgingRelease(SCDynamicStoreCopyProxies(NULL));
        if (!settings) return -1;
        if ([settings[@"ProxyAutoConfigEnable"] boolValue]) return 2;
        if (![settings[@"HTTPSEnable"] boolValue]) {
            if ([settings[@"ProxyAutoDiscoveryEnable"] boolValue]) return 2;
            if ([settings[@"SOCKSEnable"] boolValue] || [settings[@"HTTPEnable"] boolValue]) return 3;
            return 0;
        }
        NSString *host = settings[@"HTTPSProxy"];
        NSNumber *port = settings[@"HTTPSPort"];
        if (![host isKindOfClass:NSString.class] || ![port isKindOfClass:NSNumber.class]) return 3;
        if ([host containsString:@":"] && ![host hasPrefix:@"["]) {
            host = [NSString stringWithFormat:@"[%@]", host];
        }
        NSString *value = [NSString stringWithFormat:@"%@:%@",host,port];
        NSArray *list = settings[@"ExceptionsList"];
        if (list && ![list isKindOfClass:NSArray.class]) return 3;
        NSString *bypass = [list componentsJoinedByString:@";"] ?: @"";
        if (value.length >= capacity || bypass.length >= capacity) return 3;
        [value getCharacters:server range:NSMakeRange(0, value.length)];
        [bypass getCharacters:exceptions range:NSMakeRange(0, bypass.length)];
        return 1;
    }
}
