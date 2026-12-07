// Native hardware-accelerated macOS WKWebView embedded directly as a child NSView
// inside Colibri Agents' eframe window (60-120fps ProMotion scrolling, DevTools Inspector,
// local file:// CSS/JS access, live console log capture, pageZoom, network throttling,
// and native NSMenu overlays for Chrome-style device/zoom/throttling dropdowns).

#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <QuartzCore/QuartzCore.h>
#import <WebKit/WebKit.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

static NSString *const kColibriMobileUserAgent =
    @"Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) "
    @"AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";

static NSString *colibri_console_hook_js(void) {
    return
        @"(function(){"
        @"  if (window.__colibriConsoleHooked) return; window.__colibriConsoleHooked = true;"
        @"  function send(lvl, args) {"
        @"    try {"
        @"      var msg = Array.prototype.slice.call(args).map(function(a){"
        @"        if (typeof a === 'object' && a !== null) { try { return JSON.stringify(a); } catch(e) { return String(a); } }"
        @"        return String(a);"
        @"      }).join(' ');"
        @"      window.webkit.messageHandlers.colibriConsole.postMessage(lvl + '|' + msg);"
        @"    } catch(e) {}"
        @"  }"
        @"  ['log','info','warn','error'].forEach(function(fn){"
        @"    var orig = console[fn];"
        @"    console[fn] = function(){ send(fn, arguments); if (orig) return orig.apply(console, arguments); };"
        @"  });"
        @"  window.addEventListener('error', function(ev){"
        @"    send('error', [ev.message + (ev.filename ? ' (' + ev.filename + ':' + ev.lineno + ')' : '')]);"
        @"  });"
        @"  window.addEventListener('unhandledrejection', function(ev){"
        @"    send('error', ['Unhandled Promise rejection: ' + String(ev.reason)]);"
        @"  });"
        @"})();";
}

static NSString *colibri_throttle_hook_js(
    bool enabled,
    bool offline,
    uint32_t latency_ms,
    uint32_t download_kbps,
    uint32_t upload_kbps
) {
    NSString *effectiveType = @"4g";
    if (offline) {
        effectiveType = @"none";
    } else if (enabled && latency_ms >= 1500) {
        effectiveType = @"2g";
    } else if (enabled && latency_ms >= 350) {
        effectiveType = @"3g";
    }
    double downlinkMbps = download_kbps > 0 ? ((double)download_kbps / 1000.0) : 10.0;

    return [NSString stringWithFormat:
        @"(function(){"
        @"  var prevOffline = window.__colibriThrottle ? !!window.__colibriThrottle.offline : false;"
        @"  window.__colibriThrottle = {"
        @"    enabled: %@,"
        @"    offline: %@,"
        @"    latencyMs: %u,"
        @"    downloadKbps: %u,"
        @"    uploadKbps: %u,"
        @"    effectiveType: '%@',"
        @"    downlink: %.3f"
        @"  };"
        @"  if (!window.__colibriThrottleInstalled) {"
        @"    window.__colibriThrottleInstalled = true;"
        @"    var wait = function(ms){ return new Promise(function(r){ setTimeout(r, ms); }); };"
        @"    try {"
        @"      Object.defineProperty(navigator, 'onLine', {"
        @"        configurable: true,"
        @"        get: function(){ return !(window.__colibriThrottle && window.__colibriThrottle.offline); }"
        @"      });"
        @"    } catch(e) {}"
        @"    try {"
        @"      var connObj = {"
        @"        get effectiveType(){ return window.__colibriThrottle ? window.__colibriThrottle.effectiveType : '4g'; },"
        @"        get rtt(){ return window.__colibriThrottle && window.__colibriThrottle.enabled ? window.__colibriThrottle.latencyMs : 50; },"
        @"        get downlink(){ return window.__colibriThrottle && window.__colibriThrottle.enabled ? window.__colibriThrottle.downlink : 10; },"
        @"        get saveData(){ return false; }"
        @"      };"
        @"      Object.defineProperty(navigator, 'connection', { configurable: true, get: function(){ return connObj; } });"
        @"    } catch(e) {}"
        @"    if (typeof window.fetch === 'function') {"
        @"      var origFetch = window.fetch.bind(window);"
        @"      window.fetch = function(input, init) {"
        @"        var cfg = window.__colibriThrottle;"
        @"        if (!cfg || !cfg.enabled) return origFetch(input, init);"
        @"        if (cfg.offline) return Promise.reject(new TypeError('Failed to fetch (Offline throttling)'));"
        @"        var delay = Math.max(0, cfg.latencyMs || 0);"
        @"        return wait(delay).then(function(){ return origFetch(input, init); }).then(function(resp){"
        @"          if (cfg.downloadKbps > 0) {"
        @"            var cl = parseInt(resp.headers && resp.headers.get ? (resp.headers.get('content-length') || '0') : '0', 10) || 16384;"
        @"            var xferMs = Math.min(8000, Math.round((cl * 8) / cfg.downloadKbps));"
        @"            if (xferMs > 10) return wait(xferMs).then(function(){ return resp; });"
        @"          }"
        @"          return resp;"
        @"        });"
        @"      };"
        @"    }"
        @"    if (typeof XMLHttpRequest !== 'undefined') {"
        @"      var origSend = XMLHttpRequest.prototype.send;"
        @"      XMLHttpRequest.prototype.send = function(body) {"
        @"        var xhr = this;"
        @"        var cfg = window.__colibriThrottle;"
        @"        if (!cfg || !cfg.enabled) return origSend.apply(xhr, arguments);"
        @"        if (cfg.offline) {"
        @"          setTimeout(function(){ xhr.dispatchEvent(new Event('error')); }, 10);"
        @"          return;"
        @"        }"
        @"        var args = arguments;"
        @"        var delay = Math.max(0, cfg.latencyMs || 0);"
        @"        setTimeout(function(){ origSend.apply(xhr, args); }, delay);"
        @"      };"
        @"    }"
        @"  }"
        @"  if (prevOffline !== window.__colibriThrottle.offline) {"
        @"    try { window.dispatchEvent(new Event(window.__colibriThrottle.offline ? 'offline' : 'online')); } catch(e) {}"
        @"  }"
        @"})();",
        enabled ? @"true" : @"false",
        offline ? @"true" : @"false",
        latency_ms,
        download_kbps,
        upload_kbps,
        effectiveType,
        downlinkMbps
    ];
}

@interface ColibriWebViewHost : NSObject <WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler>
@property (nonatomic, strong) WKWebView *webView;
@property (nonatomic, weak) NSView *parentView;
@property (nonatomic, strong) WKUserScript *consoleHookScript;
@property (nonatomic, strong) NSMutableArray<NSString *> *consoleQueue;
@property (nonatomic, copy) NSString *lastError;
@property (nonatomic, assign) BOOL throttleEnabled;
@property (nonatomic, assign) BOOL throttleOffline;
@property (nonatomic, assign) uint32_t throttleLatencyMs;
@property (nonatomic, assign) uint32_t throttleDownloadKbps;
@property (nonatomic, assign) uint32_t throttleUploadKbps;
@property (nonatomic, assign) BOOL menuOpen;
@property (nonatomic, assign) BOOL hasPendingMenuSelection;
@property (nonatomic, assign) int32_t pendingMenuKind;
@property (nonatomic, assign) int32_t pendingMenuTag;
@end

@implementation ColibriWebViewHost

- (instancetype)initWithParentView:(NSView *)parent {
    self = [super init];
    if (!self) return nil;

    self.parentView = parent;
    self.consoleQueue = [NSMutableArray array];
    self.lastError = nil;

    WKWebViewConfiguration *cfg = [[WKWebViewConfiguration alloc] init];
    WKUserContentController *ucc = [[WKUserContentController alloc] init];

    self.consoleHookScript = [[WKUserScript alloc] initWithSource:colibri_console_hook_js()
                                                    injectionTime:WKUserScriptInjectionTimeAtDocumentStart
                                                 forMainFrameOnly:NO];
    [ucc addUserScript:self.consoleHookScript];
    [ucc addScriptMessageHandler:self name:@"colibriConsole"];
    cfg.userContentController = ucc;

    // Enable native Safari Web Inspector (right-click -> Inspect Element) & local file:// CSS/JS
    @try {
        [cfg.preferences setValue:@YES forKey:@"developerExtrasEnabled"];
        [cfg.preferences setValue:@YES forKey:@"allowFileAccessFromFileURLs"];
    } @catch (NSException *ignored) {}

    WKWebView *wv = [[WKWebView alloc] initWithFrame:NSMakeRect(0, 0, 100, 100) configuration:cfg];
    wv.navigationDelegate = self;
    wv.UIDelegate = self;
    wv.allowsBackForwardNavigationGestures = YES;
    wv.wantsLayer = YES;
    wv.layer.cornerRadius = 8.0;
    wv.layer.masksToBounds = YES;
    wv.hidden = YES;

    [parent addSubview:wv];
    self.webView = wv;
    return self;
}

- (void)handleNativeMenuItem:(NSMenuItem *)sender {
    NSNumber *kindNum = [sender representedObject];
    if ([kindNum isKindOfClass:[NSNumber class]]) {
        self.pendingMenuKind = [kindNum intValue];
        self.pendingMenuTag = (int32_t)sender.tag;
        self.hasPendingMenuSelection = YES;
        if (self.parentView) {
            [self.parentView setNeedsDisplay:YES];
        }
    }
}

- (void)userContentController:(WKUserContentController *)userContentController
      didReceiveScriptMessage:(WKScriptMessage *)message {
    if ([message.body isKindOfClass:[NSString class]]) {
        @synchronized (self.consoleQueue) {
            if (self.consoleQueue.count >= 250) {
                [self.consoleQueue removeObjectAtIndex:0];
            }
            [self.consoleQueue addObject:(NSString *)message.body];
        }
    }
}

- (void)webView:(WKWebView *)webView
decidePolicyForNavigationAction:(WKNavigationAction *)navigationAction
decisionHandler:(void (^)(WKNavigationActionPolicy))decisionHandler {
    NSURL *url = navigationAction.request.URL;
    NSString *scheme = url.scheme.lowercaseString;
    BOOL isNetwork = ([scheme isEqualToString:@"http"] || [scheme isEqualToString:@"https"]);

    if (self.throttleEnabled && self.throttleOffline && isNetwork) {
        self.lastError = @"Network is offline (Throttling: Offline)";
        decisionHandler(WKNavigationActionPolicyCancel);
        return;
    }

    if (self.throttleEnabled && self.throttleLatencyMs > 0 && isNetwork) {
        uint32_t delayMs = self.throttleLatencyMs;
        dispatch_after(
            dispatch_time(DISPATCH_TIME_NOW, (int64_t)((int64_t)delayMs * NSEC_PER_MSEC)),
            dispatch_get_main_queue(),
            ^{
                decisionHandler(WKNavigationActionPolicyAllow);
            }
        );
        return;
    }

    decisionHandler(WKNavigationActionPolicyAllow);
}

- (WKWebView *)webView:(WKWebView *)webView
createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
           forNavigationAction:(WKNavigationAction *)navigationAction
                windowFeatures:(WKWindowFeatures *)windowFeatures {
    // Open target="_blank" links seamlessly inside the same IDE browser tab
    if (navigationAction.request.URL) {
        [webView loadRequest:navigationAction.request];
    }
    return nil;
}

- (void)webView:(WKWebView *)webView didStartProvisionalNavigation:(WKNavigation *)navigation {
    self.lastError = nil;
}

- (void)webView:(WKWebView *)webView
didFailProvisionalNavigation:(WKNavigation *)navigation
      withError:(NSError *)error {
    if (error.code != NSURLErrorCancelled) {
        self.lastError = error.localizedDescription;
    }
}

- (void)webView:(WKWebView *)webView
didFailNavigation:(WKNavigation *)navigation
      withError:(NSError *)error {
    if (error.code != NSURLErrorCancelled) {
        self.lastError = error.localizedDescription;
    }
}

- (void)webView:(WKWebView *)webView
runJavaScriptAlertPanelWithMessage:(NSString *)message
initiatedByFrame:(WKFrameInfo *)frame
completionHandler:(void (^)(void))completionHandler {
    @synchronized (self.consoleQueue) {
        [self.consoleQueue addObject:[NSString stringWithFormat:@"info|[alert] %@", message ?: @""]];
    }
    completionHandler();
}

- (void)webView:(WKWebView *)webView
runJavaScriptConfirmPanelWithMessage:(NSString *)message
initiatedByFrame:(WKFrameInfo *)frame
completionHandler:(void (^)(BOOL))completionHandler {
    completionHandler(YES);
}

@end

// --- C ABI exposed to Rust ---

void *colibri_webview_create(void *parent_ns_view) {
    if (!parent_ns_view) return NULL;
    @autoreleasepool {
        NSView *parent = (__bridge NSView *)parent_ns_view;
        ColibriWebViewHost *host = [[ColibriWebViewHost alloc] initWithParentView:parent];
        if (!host) return NULL;
        return (__bridge_retained void *)host;
    }
}

void colibri_webview_destroy(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge_transfer ColibriWebViewHost *)handle;
        [host.webView.configuration.userContentController removeScriptMessageHandlerForName:@"colibriConsole"];
        host.webView.navigationDelegate = nil;
        host.webView.UIDelegate = nil;
        [host.webView stopLoading];
        [host.webView removeFromSuperview];
        host.webView = nil;
    }
}

void colibri_webview_set_frame(void *handle, double x, double y, double w, double h, bool visible) {
    if (!handle) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        WKWebView *wv = host.webView;
        NSView *parent = host.parentView;
        if (!wv || !parent) return;

        if (!visible || w < 4.0 || h < 4.0) {
            if (!wv.hidden) {
                wv.hidden = YES;
            }
            return;
        }

        NSRect pBounds = parent.bounds;
        CGFloat cocoaY = [parent isFlipped] ? y : (pBounds.size.height - y - h);
        NSRect target = NSMakeRect(x, cocoaY, w, h);
        if (!NSEqualRects(wv.frame, target)) {
            [wv setFrame:target];
        }
        if (wv.hidden) {
            wv.hidden = NO;
        }
    }
}

void colibri_webview_set_dark_mode(void *handle, bool dark) {
    if (!handle) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        if (!host.webView) return;
        NSAppearanceName name = dark ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua;
        host.webView.appearance = [NSAppearance appearanceNamed:name];
    }
}

void colibri_webview_set_zoom(void *handle, double zoom) {
    if (!handle) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        if (!host.webView) return;
        double clamped = zoom;
        if (clamped < 0.25) clamped = 0.25;
        if (clamped > 3.0) clamped = 3.0;
        if (@available(macOS 11.0, *)) {
            host.webView.pageZoom = clamped;
        }
    }
}

void colibri_webview_set_mobile_ua(void *handle, bool mobile) {
    if (!handle) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        if (!host.webView) return;
        host.webView.customUserAgent = mobile ? kColibriMobileUserAgent : nil;
    }
}

void colibri_webview_set_throttling(
    void *handle,
    bool enabled,
    bool offline,
    uint32_t latency_ms,
    uint32_t download_kbps,
    uint32_t upload_kbps
) {
    if (!handle) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        host.throttleEnabled = enabled ? YES : NO;
        host.throttleOffline = offline ? YES : NO;
        host.throttleLatencyMs = latency_ms;
        host.throttleDownloadKbps = download_kbps;
        host.throttleUploadKbps = upload_kbps;

        if (!offline && host.lastError && [host.lastError containsString:@"Throttling: Offline"]) {
            host.lastError = nil;
        }

        WKWebView *wv = host.webView;
        if (!wv) return;

        NSString *js = colibri_throttle_hook_js(enabled, offline, latency_ms, download_kbps, upload_kbps);
        WKUserContentController *ucc = wv.configuration.userContentController;
        [ucc removeAllUserScripts];
        if (host.consoleHookScript) {
            [ucc addUserScript:host.consoleHookScript];
        }
        if (enabled) {
            WKUserScript *tScript = [[WKUserScript alloc] initWithSource:js
                                                           injectionTime:WKUserScriptInjectionTimeAtDocumentStart
                                                        forMainFrameOnly:NO];
            [ucc addUserScript:tScript];
        }
        // Apply immediately to the currently loaded page
        [wv evaluateJavaScript:js completionHandler:nil];
    }
}

void colibri_webview_show_menu(
    void *handle,
    int32_t menu_kind,
    double x,
    double y,
    const char *spec_utf8
) {
    if (!handle || !spec_utf8) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        if (host.menuOpen) return;
        NSString *spec = [NSString stringWithUTF8String:spec_utf8];
        if (!spec || spec.length == 0) return;

        host.menuOpen = YES;
        __weak ColibriWebViewHost *weakHost = host;
        dispatch_async(dispatch_get_main_queue(), ^{
            ColibriWebViewHost *strongHost = weakHost;
            if (!strongHost) return;
            NSView *parent = strongHost.parentView;
            if (!parent) {
                strongHost.menuOpen = NO;
                return;
            }

            NSMenu *menu = [[NSMenu alloc] initWithTitle:@""];
            menu.autoenablesItems = NO;

            NSArray<NSString *> *lines = [spec componentsSeparatedByString:@"\n"];
            for (NSString *line in lines) {
                if (line.length == 0) continue;
                if ([line isEqualToString:@"S"]) {
                    [menu addItem:[NSMenuItem separatorItem]];
                } else if ([line hasPrefix:@"H|"]) {
                    NSString *title = [line substringFromIndex:2];
                    if (@available(macOS 14.0, *)) {
                        [menu addItem:[NSMenuItem sectionHeaderWithTitle:title]];
                    } else {
                        NSMenuItem *hdr = [[NSMenuItem alloc] initWithTitle:title action:nil keyEquivalent:@""];
                        hdr.enabled = NO;
                        [menu addItem:hdr];
                    }
                } else if ([line hasPrefix:@"I|"]) {
                    NSString *rest = [line substringFromIndex:2];
                    NSRange firstPipe = [rest rangeOfString:@"|"];
                    if (firstPipe.location == NSNotFound) continue;
                    NSString *tagStr = [rest substringToIndex:firstPipe.location];
                    NSString *afterTag = [rest substringFromIndex:firstPipe.location + 1];
                    NSRange secondPipe = [afterTag rangeOfString:@"|"];
                    if (secondPipe.location == NSNotFound) continue;
                    NSString *chkStr = [afterTag substringToIndex:secondPipe.location];
                    NSString *title = [afterTag substringFromIndex:secondPipe.location + 1];

                    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title
                                                                  action:@selector(handleNativeMenuItem:)
                                                           keyEquivalent:@""];
                    item.target = strongHost;
                    item.tag = [tagStr integerValue];
                    item.representedObject = @(menu_kind);
                    item.state = [chkStr isEqualToString:@"1"] ? NSControlStateValueOn : NSControlStateValueOff;
                    item.enabled = YES;
                    [menu addItem:item];
                }
            }

            CGFloat cocoaY = [parent isFlipped] ? y : (parent.bounds.size.height - y);
            [menu popUpMenuPositioningItem:nil atLocation:NSMakePoint(x, cocoaY) inView:parent];
            strongHost.menuOpen = NO;
        });
    }
}

bool colibri_webview_pop_menu_selection(void *handle, int32_t *out_kind, int32_t *out_tag) {
    if (!handle || !out_kind || !out_tag) return false;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        if (!host.hasPendingMenuSelection) return false;
        *out_kind = host.pendingMenuKind;
        *out_tag = host.pendingMenuTag;
        host.hasPendingMenuSelection = NO;
        return true;
    }
}

void colibri_webview_navigate(void *handle, const char *url_cstr) {
    if (!handle || !url_cstr) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        NSString *raw = [NSString stringWithUTF8String:url_cstr];
        if (!raw || raw.length == 0) return;

        NSURL *url = nil;
        if ([raw hasPrefix:@"file://"]) {
            url = [NSURL URLWithString:[raw stringByAddingPercentEncodingWithAllowedCharacters:[NSCharacterSet URLQueryAllowedCharacterSet]]];
            if (!url) {
                NSString *path = [raw substringFromIndex:7];
                url = [NSURL fileURLWithPath:path];
            }
        } else {
            url = [NSURL URLWithString:raw];
        }
        if (!url) return;

        host.lastError = nil;
        if ([url isFileURL]) {
            NSURL *readDir = [url URLByDeletingLastPathComponent];
            [host.webView loadFileURL:url allowingReadAccessToURL:readDir];
        } else {
            NSURLRequest *req = [NSURLRequest requestWithURL:url
                                                 cachePolicy:NSURLRequestReloadIgnoringLocalCacheData
                                             timeoutInterval:30.0];
            [host.webView loadRequest:req];
        }
    }
}

void colibri_webview_go_back(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        if ([host.webView canGoBack]) [host.webView goBack];
    }
}

void colibri_webview_go_forward(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        if ([host.webView canGoForward]) [host.webView goForward];
    }
}

void colibri_webview_reload(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        [host.webView reloadFromOrigin];
    }
}

void colibri_webview_stop(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        [host.webView stopLoading];
    }
}

void colibri_webview_eval_js(void *handle, const char *js_cstr) {
    if (!handle || !js_cstr) return;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        NSString *js = [NSString stringWithUTF8String:js_cstr];
        if (js.length > 0) {
            [host.webView evaluateJavaScript:js completionHandler:nil];
        }
    }
}

typedef struct {
    bool is_loading;
    double progress;
    bool can_go_back;
    bool can_go_forward;
} ColibriWebViewFlags;

static void copy_nsstring_to_buf(NSString *s, char *buf, size_t cap) {
    if (!buf || cap == 0) return;
    if (!s || s.length == 0) {
        buf[0] = '\0';
        return;
    }
    const char *utf8 = [s UTF8String];
    if (!utf8) {
        buf[0] = '\0';
        return;
    }
    size_t n = strlen(utf8);
    if (n >= cap) n = cap - 1;
    memcpy(buf, utf8, n);
    buf[n] = '\0';
}

ColibriWebViewFlags colibri_webview_get_state(
    void *handle,
    char *url_buf, size_t url_cap,
    char *title_buf, size_t title_cap,
    char *err_buf, size_t err_cap
) {
    ColibriWebViewFlags out = { false, 0.0, false, false };
    if (url_buf && url_cap > 0) url_buf[0] = '\0';
    if (title_buf && title_cap > 0) title_buf[0] = '\0';
    if (err_buf && err_cap > 0) err_buf[0] = '\0';
    if (!handle) return out;

    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        WKWebView *wv = host.webView;
        if (!wv) return out;

        out.is_loading = wv.loading;
        out.progress = wv.estimatedProgress;
        out.can_go_back = [wv canGoBack];
        out.can_go_forward = [wv canGoForward];

        copy_nsstring_to_buf(wv.URL.absoluteString, url_buf, url_cap);
        copy_nsstring_to_buf(wv.title, title_buf, title_cap);
        copy_nsstring_to_buf(host.lastError, err_buf, err_cap);
    }
    return out;
}

size_t colibri_webview_pop_console(void *handle, char *buf, size_t cap) {
    if (!handle || !buf || cap == 0) return 0;
    @autoreleasepool {
        ColibriWebViewHost *host = (__bridge ColibriWebViewHost *)handle;
        NSString *item = nil;
        @synchronized (host.consoleQueue) {
            if (host.consoleQueue.count > 0) {
                item = host.consoleQueue.firstObject;
                [host.consoleQueue removeObjectAtIndex:0];
            }
        }
        if (!item) {
            buf[0] = '\0';
            return 0;
        }
        copy_nsstring_to_buf(item, buf, cap);
        return strlen(buf);
    }
}
