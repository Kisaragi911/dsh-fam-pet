// AppKit notifications and window geometry only. Never request window images,
// titles, accessibility access or input monitoring.
#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>

static NSMutableArray *tokens;
static NSTimer *fallback;

typedef void (^Activity)(uint32_t);

static void observe(NSNotificationCenter *center, NSNotificationName name,
                    id object, uint32_t code, Activity callback) {
    id token = [center addObserverForName:name object:object queue:NSOperationQueue.mainQueue
                              usingBlock:^(NSNotification *note) {
        (void)note;
        // Do not reenter layout in the middle of a screen change.
        dispatch_async(dispatch_get_main_queue(), ^{ callback(code); });
    }];
    [tokens addObject:@[center, token]];
}

void fam_stop_activity(void) {
    [fallback invalidate];
    fallback = nil;
    for (NSArray *pair in tokens) [pair[0] removeObserver:pair[1]];
    tokens = nil;
}

void fam_watch_activity(NSWindow *pet, Activity callback) {
    fam_stop_activity();
    tokens = [NSMutableArray array];
    NSNotificationCenter *ws = NSWorkspace.sharedWorkspace.notificationCenter;
    NSNotificationCenter *app = NSNotificationCenter.defaultCenter;
    observe(ws, NSWorkspaceWillSleepNotification, nil, 1, callback);
    observe(ws, NSWorkspaceDidWakeNotification, nil, 2, callback);
    observe(ws, NSWorkspaceScreensDidSleepNotification, nil, 3, callback);
    observe(ws, NSWorkspaceScreensDidWakeNotification, nil, 4, callback);
    observe(ws, NSWorkspaceSessionDidResignActiveNotification, nil, 5, callback);
    observe(ws, NSWorkspaceSessionDidBecomeActiveNotification, nil, 6, callback);
    observe(ws, NSWorkspaceActiveSpaceDidChangeNotification, nil, 7, callback);
    observe(ws, NSWorkspaceDidActivateApplicationNotification, nil, 7, callback);
    observe(app, NSApplicationDidChangeScreenParametersNotification, nil, 8, callback);
    observe(app, NSWindowDidChangeScreenNotification, pet, 7, callback);
    observe(app, NSProcessInfoPowerStateDidChangeNotification, nil, 9, callback);
    // A borderless player may resize without changing Space or active app.
    fallback = [NSTimer scheduledTimerWithTimeInterval:2 repeats:YES block:^(NSTimer *timer) {
        (void)timer;
        callback(0);
    }];
    fallback.tolerance = 0.35;
}

void fam_defer_checks(bool defer) {
    fallback.fireDate = defer ? NSDate.distantFuture : [NSDate dateWithTimeIntervalSinceNow:2];
}

bool fam_low_power(void) {
    if (@available(macOS 12.0, *)) return NSProcessInfo.processInfo.lowPowerModeEnabled;
    return false;
}

// -1 means the window server or display geometry isn't ready after wake.
int fam_fullscreen(NSWindow *pet) {
    NSScreen *screen = pet.screen;
    if (!screen) {
        for (NSScreen *candidate in NSScreen.screens) {
            if (NSPointInRect(NSMakePoint(NSMidX(pet.frame), NSMidY(pet.frame)), candidate.frame)) {
                screen = candidate;
                break;
            }
        }
    }
    // A disconnected display can leave an ordered-out window off screen.
    // Use the same fallback as arrange() until AppKit moves it.
    if (!screen) screen = NSScreen.mainScreen;
    if (!screen || !NSScreen.screens.count) return -1;
    pid_t front = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    if (front <= 0) return -1;
    if (front == NSProcessInfo.processInfo.processIdentifier) return 0;
    // CG uses the top left of the primary screen; AppKit uses bottom left.
    CGRect bounds = screen.frame;
    bounds.origin.y = NSMaxY(NSScreen.screens.firstObject.frame) - NSMaxY(screen.frame);
    CGFloat inset = 0;
    if (@available(macOS 12.0, *)) {
        if (NSApp.currentSystemPresentationOptions & NSApplicationPresentationFullScreen)
            inset = screen.safeAreaInsets.top;
    }
    NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
    if (!windows) return -1;
    for (NSDictionary *row in windows) {
        if ([row[(__bridge id)kCGWindowOwnerPID] intValue] != front ||
            [row[(__bridge id)kCGWindowLayer] intValue] != 0 ||
            [row[(__bridge id)kCGWindowAlpha] doubleValue] <= 0) continue;
        CGRect frame;
        if (!CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)row[(__bridge id)kCGWindowBounds], &frame))
            continue;
        // A normal zoomed window still leaves the menu bar or Dock uncovered.
        if (CGRectGetMinX(frame) <= CGRectGetMinX(bounds) + 1 &&
            CGRectGetMaxX(frame) >= CGRectGetMaxX(bounds) - 1 &&
            CGRectGetMinY(frame) <= CGRectGetMinY(bounds) + inset + 1 &&
            CGRectGetMaxY(frame) >= CGRectGetMaxY(bounds) - 1) return 1;
    }
    return 0;
}

// Local to the verification process. This never sleeps the machine.
void fam_test_sleep(bool wake) {
    NSNotificationCenter *ws = NSWorkspace.sharedWorkspace.notificationCenter;
    [ws postNotificationName:wake ? NSWorkspaceDidWakeNotification : NSWorkspaceWillSleepNotification object:nil];
}
