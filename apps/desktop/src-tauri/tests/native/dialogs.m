#import <AppKit/AppKit.h>

static void inspect(NSView *view, NSMutableArray<NSButton *> *buttons, NSMutableString *text) {
    if ([view isKindOfClass:NSButton.class]) [buttons addObject:(NSButton *)view];
    if ([view isKindOfClass:NSTextField.class]) [text appendString:((NSTextField *)view).stringValue];
    if ([view isKindOfClass:NSTextView.class]) [text appendString:((NSTextView *)view).string];
    for (NSView *child in view.subviews)
        inspect(child, buttons, text);
}

// Only the sheet belonging to the test's own window can receive a click.
int xiuer_test_dialog(void *parent, int confirm, const char *expected, const char *folder) {
    __block int result = 0;
    dispatch_sync(dispatch_get_main_queue(), ^{
        NSWindow *win = [(__bridge NSWindow *)parent attachedSheet];
        if (!win.isVisible || !win.contentView) return;
        NSString *action = folder ? @"保留现状并结束复核" : @"清除会话";
        NSString *title = folder ? @"确认已检查当前文件？" : @"清除本机会话？";
        NSMutableString *text = [NSMutableString string];
        NSMutableArray<NSButton *> *buttons = [NSMutableArray array];
        inspect(win.contentView, buttons, text);
        NSButton *cancel = nil, *ok = nil;
        for (NSButton *btn in buttons) {
            if ([btn.title isEqualToString:@"取消"]) cancel = btn;
            if ([btn.title isEqualToString:action]) ok = btn;
        }
        if (!ok.enabled || !cancel.enabled) return;
        if (![text containsString:title] && ![win.title isEqualToString:title]) return;
        if (![text containsString:[NSString stringWithUTF8String:expected]]) return;
        if (folder && (![text containsString:@"README.md"] ||
                       ![text containsString:[NSString stringWithUTF8String:folder]]))
            return;
        BOOL safe = win.defaultButtonCell == cancel.cell || [cancel.keyEquivalent isEqualToString:@"\r"];
        NSButton *choice = confirm && safe ? ok : cancel;
        [choice performClick:nil];
        result = safe ? 1 : -1;
    });
    return result;
}
