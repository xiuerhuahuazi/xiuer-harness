#import <AppKit/AppKit.h>

// Deliver ordinary key events to this test window only. The system input
// method, not the driver, owns composition, candidate selection and commit.
static BOOL key(NSWindow *window, unsigned short code) {
    if (!window.isKeyWindow || !NSApp.active) return NO;
    NSResponder *target = window.firstResponder;
    // Construct a native key event, never post to the system event queue.
    CGEventRef raw = CGEventCreateKeyboardEvent(NULL, code, true);
    if (!raw) return NO;
    CGEventSetFlags(raw, 0);
    NSEvent *event = [NSEvent eventWithCGEvent:raw];
    CFRelease(raw);
    [target keyDown:event];
    return YES;
}

int xiuer_test_pinyin(void *parent, int enter) {
    __block NSTextInputContext *input;
    __block NSString *saved;
    __block int status = 0;
    NSString *pinyin = @"com.apple.inputmethod.SCIM.ITABC";
    NSWindow *window = (__bridge NSWindow *)parent;
    dispatch_sync(dispatch_get_main_queue(), ^{
        if (@available(macOS 14.0, *)) [NSApp activate];
        [window makeKeyAndOrderFront:nil];
    });
    [NSThread sleepForTimeInterval:0.35];
    dispatch_sync(dispatch_get_main_queue(), ^{
        if (![window.firstResponder isKindOfClass:NSView.class]) {
            status = 1;
            return;
        }
        input = ((NSView *)window.firstResponder).inputContext;
        saved = input.selectedKeyboardInputSource;
        if (!window.isKeyWindow) {
            status = 5;
            return;
        }
        if (!input) {
            status = 6;
            return;
        }
        if (!saved) {
            status = 7;
            return;
        }
        if (![input.keyboardInputSources containsObject:pinyin]) {
            status = 8;
            return;
        }
        input.selectedKeyboardInputSource = pinyin;
    });
    if (status) return status;
    static const unsigned short codes[] = {8, 14, 1, 4, 34}; // c e s h i
    @try {
        for (int i = 0; i < 6 && !status; ++i) {
            [NSThread sleepForTimeInterval:i == 0 || i == 5 ? 0.45 : 0.10];
            dispatch_sync(dispatch_get_main_queue(), ^{
                if (![input.selectedKeyboardInputSource isEqualToString:pinyin] ||
                    ![window.firstResponder isKindOfClass:NSView.class] ||
                    ((NSView *)window.firstResponder).inputContext != input) {
                    status = 2;
                    return;
                }
                if (!key(window, i < 5 ? codes[i] : (enter ? 36 : 49))) status = 3;
            });
        }
        [NSThread sleepForTimeInterval:0.4];
    } @finally {
        dispatch_sync(dispatch_get_main_queue(), ^{
            input.selectedKeyboardInputSource = saved;
            if (![input.selectedKeyboardInputSource isEqualToString:saved]) status = 4;
        });
    }
    return status;
}
