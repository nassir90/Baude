// Web pages laid over a part of a window: WKWebView, moved with the drawing, in the same transaction as the frame that moves it.
#import "native.h"
#import <ImageIO/ImageIO.h>

@interface Page : WKWebView
// Its own: a window's is one for all of its tabs, and ⌘Z would take back what was done in another.
@property(strong) NSUndoManager *edits;
@end
@class Driven;

@interface Holder : NSView <WKNavigationDelegate, WKUIDelegate, WKDownloadDelegate, WKScriptMessageHandler>
@property uint32_t n, slot;
@property(strong) Page *page;
@property(strong) NSSet<NSString *> *keys;
@property(copy) NSString *profile;
// The sites that may have the camera or the microphone while this page's open: "camera https://…".
@property(strong) NSMutableSet<NSString *> *allowed;
@property(strong) WKContentWorld *world;
// Where the drawing last put it, in the window's points from its top left, and how wide and tall the window was then.
@property NSRect at;
@property NSSize room;
@property bool shown, fixed;
// What's asked of it from elsewhere goes by this (driven.m).
@property(strong) Driven *by;
- (bool)coming;
@end

static NSMutableArray<Holder *> *g_pages;
// Pages closed while a file of theirs was coming, kept till it has.
static NSMutableArray<Holder *> *g_leaving;
// What pages ask, waiting for an answer.
static NSMutableDictionary<NSNumber *, void (^)(NSDictionary *)> *g_asks;
static NSMutableDictionary<NSNumber *, Holder *> *g_askers;
static int g_ask, g_download;

static Holder *held(uint32_t slot) {
    for (Holder *h in g_pages) if (h.slot == slot) return h;
    return nil;
}
static Holder *holder_of(NSView *v) {
    for (; v; v = v.superview) if ([v isKindOfClass:Holder.class]) return (Holder *)v;
    return nil;
}

bool web_at(NSWindow *w, NSPoint p) {
    bool any = false;
    for (Holder *h in g_pages) if (h.window == w && !h.isHidden) { any = true; break; }
    if (!any) return false;
    NSView *root = w.contentView.superview ?: w.contentView;
    return holder_of([root hitTest:root.superview ? [root.superview convertPoint:p fromView:nil] : p]) != nil;
}
WKWebView *web_focused(NSWindow *w) {
    NSResponder *r = w.firstResponder;
    return [r isKindOfClass:NSView.class] ? holder_of((NSView *)r).page : nil;
}
static bool driven_told(Holder *h, NSString *what, NSDictionary *d);
static void driven_away(Holder *h);
static Driven *driven_person(NSString *profile);
static bool driven_unseen(Holder *h);

static NSString *chord_of(NSEvent *e) {
    NSEventModifierFlags f = e.modifierFlags;
    NSMutableString *s = [NSMutableString string];
    if (f & NSEventModifierFlagCommand) [s appendString:@"cmd+"];
    if (f & NSEventModifierFlagShift) [s appendString:@"shift+"];
    if (f & NSEventModifierFlagOption) [s appendString:@"opt+"];
    if (f & NSEventModifierFlagControl) [s appendString:@"ctrl+"];
    NSString *c = [e charactersByApplyingModifiers:0].lowercaseString;
    return [s stringByAppendingString:c ?: @""];
}
bool web_keeps(WKWebView *view, NSEvent *e) {
    static NSSet *editing;
    if (!editing) editing = [NSSet setWithArray:@[@"cmd+c", @"cmd+v", @"cmd+x", @"cmd+a", @"cmd+z", @"cmd+shift+z", @"cmd+shift+v", @"cmd+b", @"cmd+i", @"cmd+u"]];
    unichar c = e.charactersIgnoringModifiers.length ? [e.charactersIgnoringModifiers characterAtIndex:0] : 0;
    // (⌘ with an arrow or delete moves and deletes by lines)
    if (c >= 0xF700 || c == 127 || c == 13) return true;
    NSString *chord = chord_of(e);
    return [editing containsObject:chord] || [holder_of(view).keys containsObject:chord];
}

static void told(Holder *h, NSString *what, NSDictionary *more) {
    NSMutableDictionary *d = [NSMutableDictionary dictionaryWithDictionary:more ?: @{}];
    d[@"id"] = @(h.slot);
    d[@"what"] = what;
    if (h.by && driven_told(h, what, d)) return;
    tell(h.n, @"web", d);
}

@implementation Page
- (NSUndoManager *)undoManager { if (!_edits) _edits = [NSUndoManager new]; return _edits; }
- (void)undo:(id)from { (void)from; if (_edits.canUndo) [_edits undo]; }
- (void)redo:(id)from { (void)from; if (_edits.canRedo) [_edits redo]; }
// (a test's window is never the one in front, where a press only brings it there)
- (BOOL)acceptsFirstMouse:(NSEvent *)e { return g_quiet || [super acceptsFirstMouse:e]; }
- (BOOL)becomeFirstResponder { BOOL ok = [super becomeFirstResponder]; if (ok) told(holder_of(self), @"focus", @{ @"on": @YES }); return ok; }
- (BOOL)resignFirstResponder { BOOL ok = [super resignFirstResponder]; if (ok) told(holder_of(self), @"focus", @{ @"on": @NO }); return ok; }
@end

static void asks(Holder *h, NSString *kind, NSDictionary *more, void (^done)(NSDictionary *)) {
    int n = ++g_ask;
    g_asks[@(n)] = [done copy];
    g_askers[@(n)] = h;
    NSMutableDictionary *d = [more mutableCopy];
    d[@"ask"] = @(n);
    d[@"kind"] = kind;
    told(h, @"ask", d);
}
static void answered(NSNumber *n, NSDictionary *d) {
    void (^done)(NSDictionary *) = g_asks[n];
    [g_asks removeObjectForKey:n];
    [g_askers removeObjectForKey:n];
    if (done) done(d);
}
// Nobody's going to answer: its page went on, or is gone.
static void let_go(Holder *h) { for (NSNumber *n in g_askers.allKeys) if (g_askers[n] == h) answered(n, @{}); }

// WebKit lets files sleep while none of the app's pages is in sight: the window put away or covered, or the list of downloads itself in front.
// So while one's coming there's an empty page of ours, a point wide and seen by nobody, that counts as in sight.
static void stay_awake(void) {
    static NSWindow *w;
    bool coming = g_leaving.count > 0;
    for (Holder *h in g_pages) if (h.coming) coming = true;
    if (!coming) { [w orderOut:nil]; w = nil; return; }
    if (w) return;
    w = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 1, 1) styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
    w.releasedWhenClosed = NO;
    w.alphaValue = 0;
    w.ignoresMouseEvents = YES;
    w.canHide = NO;
    w.excludedFromWindowsMenu = YES;
    w.accessibilityElement = NO;
    w.level = kCGDesktopWindowLevel - 1;
    w.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorStationary | NSWindowCollectionBehaviorIgnoresCycle;
    WKWebViewConfiguration *c = [WKWebViewConfiguration new];
    c.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
    WKWebView *p = [[WKWebView alloc] initWithFrame:w.contentView.bounds configuration:c];
    SEL covered = NSSelectorFromString(@"_setWindowOcclusionDetectionEnabled:");
    if ([p respondsToSelector:covered]) ((void (*)(id, SEL, BOOL))[p methodForSelector:covered])(p, covered, NO);
    [w.contentView addSubview:p];
    [p loadHTMLString:@"" baseURL:nil];
    [w orderFrontRegardless];
}

static NSString *downloads(void) {
    NSString *own = NSProcessInfo.processInfo.environment[@"BAUDE_SAVE"];
    return own.length ? own : [NSSearchPathForDirectoriesInDomains(NSDownloadsDirectory, NSUserDomainMask, YES).firstObject ?: NSHomeDirectory() stringByStandardizingPath];
}

@implementation Holder {
    NSMutableDictionary<NSValue *, NSMutableDictionary *> *_downloads;
}
- (BOOL)isFlipped { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)e { (void)e; return YES; }

- (void)observeValueForKeyPath:(NSString *)k ofObject:(id)o change:(NSDictionary *)c context:(void *)x {
    (void)c; (void)x;
    if ([o isKindOfClass:NSProgress.class]) {
        NSProgress *p = o;
        on_main(^{
            for (NSValue *v in self->_downloads) {
                NSMutableDictionary *d = self->_downloads[v];
                if (d[@"progress"] != p) continue;
                double now = CFAbsoluteTimeGetCurrent();
                if (now - [d[@"told"] doubleValue] < 0.2) return;
                d[@"told"] = @(now);
                told(self, @"download", @{ @"n": d[@"n"], @"name": d[@"name"], @"path": d[@"path"], @"part": @(p.fractionCompleted) });
            }
        });
        return;
    }
    Page *p = self.page;
    if ([k isEqualToString:@"title"]) told(self, @"title", @{ @"title": p.title ?: @"" });
    else if ([k isEqualToString:@"loading"] || [k isEqualToString:@"estimatedProgress"]) told(self, @"loading", @{ @"on": @(p.isLoading), @"part": @(p.estimatedProgress) });
    else if ([k isEqualToString:@"underPageBackgroundColor"]) self.layer.backgroundColor = p.underPageBackgroundColor.CGColor;
    else told(self, @"address", @{ @"url": p.URL.absoluteString ?: @"", @"back": @(p.canGoBack), @"forward": @(p.canGoForward), @"secure": @(p.hasOnlySecureContent) });
}
- (void)watch:(bool)on {
    for (NSString *k in @[@"title", @"URL", @"canGoBack", @"canGoForward", @"loading", @"estimatedProgress", @"hasOnlySecureContent", @"underPageBackgroundColor"]) {
        if (on) [self.page addObserver:self forKeyPath:k options:0 context:NULL]; else [self.page removeObserver:self forKeyPath:k];
    }
}

// ---- Going places ----

- (void)webView:(WKWebView *)v decidePolicyForNavigationAction:(WKNavigationAction *)a decisionHandler:(void (^)(WKNavigationActionPolicy))done {
    (void)v;
    if (a.shouldPerformDownload) return done(WKNavigationActionPolicyDownload);
    NSString *scheme = a.request.URL.scheme.lowercaseString;
    // (a test's pages are this Mac's own. WebKit reaches the network from a program of its own, which the test's sandbox doesn't hold)
    if ((g_quiet || g_headless) && [scheme hasPrefix:@"http"] && ![@[@"127.0.0.1", @"localhost"] containsObject:a.request.URL.host ?: @""] && ![a.request.URL.host hasSuffix:@".localhost"]) {
        note([@"! kept off " stringByAppendingString:a.request.URL.absoluteString]);
        if (a.targetFrame.isMainFrame) told(self, @"failed", @{ @"url": a.request.URL.absoluteString, @"error": @"a test opens nothing on the internet" });
        return done(WKNavigationActionPolicyCancel);
    }
    NSString *stuck = [scheme hasPrefix:@"http"] ? route_goes(self.profile, a.request.URL) : nil;
    if (stuck) {
        if (a.targetFrame.isMainFrame) told(self, @"failed", @{ @"url": a.request.URL.absoluteString, @"error": stuck });
        return done(WKNavigationActionPolicyCancel);
    }
    if (a.navigationType == WKNavigationTypeLinkActivated && ((a.modifierFlags & NSEventModifierFlagCommand) || a.buttonNumber == 4)) {
        told(self, @"open", @{ @"url": a.request.URL.absoluteString ?: @"", @"front": (a.modifierFlags & NSEventModifierFlagShift) ? @YES : @NO });
        return done(WKNavigationActionPolicyCancel);
    }
    // (mailto:, an app's own scheme: the Mac's to open, only when it was pressed)
    if (scheme.length && ![WKWebView handlesURLScheme:scheme] && ![scheme isEqualToString:@"about"] && ![scheme isEqualToString:@"blob"] && ![scheme isEqualToString:@"data"] && ![scheme isEqualToString:@"javascript"]) {
        if (a.navigationType == WKNavigationTypeLinkActivated && !g_quiet) [NSWorkspace.sharedWorkspace openURL:a.request.URL];
        return done(WKNavigationActionPolicyCancel);
    }
    done(WKNavigationActionPolicyAllow);
}
- (void)webView:(WKWebView *)v decidePolicyForNavigationResponse:(WKNavigationResponse *)r decisionHandler:(void (^)(WKNavigationResponsePolicy))done {
    (void)v;
    NSString *kept = [r.response isKindOfClass:NSHTTPURLResponse.class] ? [(NSHTTPURLResponse *)r.response valueForHTTPHeaderField:@"Content-Disposition"].lowercaseString : nil;
    done(r.canShowMIMEType && ![kept hasPrefix:@"attachment"] ? WKNavigationResponsePolicyAllow : WKNavigationResponsePolicyDownload);
}
- (void)webView:(WKWebView *)v didCommitNavigation:(WKNavigation *)n { (void)v; (void)n; let_go(self); }
- (void)webView:(WKWebView *)v didFinishNavigation:(WKNavigation *)n {
    (void)n;
    [v callAsyncJavaScript:@"const l = [...document.querySelectorAll('link[rel~=icon],link[rel=apple-touch-icon]')]; const b = l.find(x => /svg/.test(x.type || x.href)) || l.sort((a, b) => (parseInt(b.sizes?.value) || 16) - (parseInt(a.sizes?.value) || 16))[0]; return b ? b.href : (/^http/.test(location.protocol) ? location.origin + '/favicon.ico' : '')"
                 arguments:nil inFrame:nil inContentWorld:self.world completionHandler:^(id x, NSError *e) { if (!e) told(self, @"icon", @{ @"url": [x isKindOfClass:NSString.class] ? x : @"" }); }];
}
- (void)failed:(NSError *)e {
    // (stopped, or gone on to be a download: neither's a failure)
    if (([e.domain isEqualToString:NSURLErrorDomain] && e.code == NSURLErrorCancelled) || ([e.domain isEqualToString:@"WebKitErrorDomain"] && e.code == 102)) return;
    NSURL *u = e.userInfo[NSURLErrorFailingURLErrorKey];
    told(self, @"failed", @{ @"url": u.absoluteString ?: self.page.URL.absoluteString ?: @"", @"error": e.localizedDescription ?: @"" });
}
- (void)webView:(WKWebView *)v didFailProvisionalNavigation:(WKNavigation *)n withError:(NSError *)e { (void)v; (void)n; [self failed:e]; }
- (void)webView:(WKWebView *)v didFailNavigation:(WKNavigation *)n withError:(NSError *)e { (void)v; (void)n; [self failed:e]; }
- (void)webViewWebContentProcessDidTerminate:(WKWebView *)v { (void)v; let_go(self); told(self, @"crashed", nil); }
- (WKWebView *)webView:(WKWebView *)v createWebViewWithConfiguration:(WKWebViewConfiguration *)c forNavigationAction:(WKNavigationAction *)a windowFeatures:(WKWindowFeatures *)f {
    (void)v; (void)c; (void)f;
    told(self, @"open", @{ @"url": a.request.URL.absoluteString ?: @"", @"front": @YES });
    return nil;
}
- (void)webViewDidClose:(WKWebView *)v { (void)v; told(self, @"closed", nil); }
- (void)userContentController:(WKUserContentController *)c didReceiveScriptMessage:(WKScriptMessage *)m {
    (void)c;
    told(self, @"said", @{ @"body": [NSJSONSerialization isValidJSONObject:@[m.body]] ? m.body : [m.body description] });
}

// ---- What a page asks ----

- (NSString *)site:(WKFrameInfo *)f { return f.securityOrigin.host.length ? f.securityOrigin.host : @""; }
- (void)webView:(WKWebView *)v runJavaScriptAlertPanelWithMessage:(NSString *)m initiatedByFrame:(WKFrameInfo *)f completionHandler:(void (^)(void))done {
    (void)v;
    asks(self, @"alert", @{ @"message": m, @"page": [self site:f] }, ^(NSDictionary *d) { (void)d; done(); });
}
- (void)webView:(WKWebView *)v runJavaScriptConfirmPanelWithMessage:(NSString *)m initiatedByFrame:(WKFrameInfo *)f completionHandler:(void (^)(BOOL))done {
    (void)v;
    asks(self, @"confirm", @{ @"message": m, @"page": [self site:f] }, ^(NSDictionary *d) { done([d[@"ok"] boolValue]); });
}
- (void)webView:(WKWebView *)v runJavaScriptTextInputPanelWithPrompt:(NSString *)m defaultText:(NSString *)t initiatedByFrame:(WKFrameInfo *)f completionHandler:(void (^)(NSString *))done {
    (void)v;
    asks(self, @"prompt", @{ @"message": m, @"default": t ?: @"", @"page": [self site:f] }, ^(NSDictionary *d) { done([d[@"ok"] boolValue] ? d[@"text"] ?: @"" : nil); });
}
- (void)webView:(WKWebView *)v runOpenPanelWithParameters:(WKOpenPanelParameters *)p initiatedByFrame:(WKFrameInfo *)f completionHandler:(void (^)(NSArray<NSURL *> *))done {
    (void)v;
    asks(self, @"files", @{ @"many": @(p.allowsMultipleSelection), @"folders": @(p.allowsDirectories), @"page": [self site:f] }, ^(NSDictionary *d) {
        NSMutableArray *u = [NSMutableArray array];
        for (NSString *path in d[@"files"]) [u addObject:[NSURL fileURLWithPath:path.stringByExpandingTildeInPath]];
        done(u.count ? u : nil);
    });
}
- (void)webView:(WKWebView *)v didReceiveAuthenticationChallenge:(NSURLAuthenticationChallenge *)c completionHandler:(void (^)(NSURLSessionAuthChallengeDisposition, NSURLCredential *))done {
    (void)v;
    NSURLProtectionSpace *s = c.protectionSpace;
    // (a test's own server on this computer, whose certificate nobody signed: a sign-in is only for https)
    if (g_quiet && [s.authenticationMethod isEqual:NSURLAuthenticationMethodServerTrust] && [s.host isEqual:@"127.0.0.1"]) return done(NSURLSessionAuthChallengeUseCredential, [NSURLCredential credentialForTrust:s.serverTrust]);
    if (![@[NSURLAuthenticationMethodHTTPBasic, NSURLAuthenticationMethodHTTPDigest, NSURLAuthenticationMethodDefault] containsObject:s.authenticationMethod])
        return done(NSURLSessionAuthChallengePerformDefaultHandling, nil);
    asks(self, @"sign_in", @{ @"host": s.host ?: @"", @"realm": s.realm ?: @"", @"again": c.previousFailureCount > 0 ? @YES : @NO }, ^(NSDictionary *d) {
        if (![d[@"ok"] boolValue]) return done(NSURLSessionAuthChallengeCancelAuthenticationChallenge, nil);
        done(NSURLSessionAuthChallengeUseCredential, [NSURLCredential credentialWithUser:d[@"user"] ?: @"" password:d[@"password"] ?: @"" persistence:NSURLCredentialPersistenceForSession]);
    });
}

- (void)webView:(WKWebView *)v requestMediaCapturePermissionForOrigin:(WKSecurityOrigin *)o initiatedByFrame:(WKFrameInfo *)f type:(WKMediaCaptureType)type decisionHandler:(void (^)(WKPermissionDecision))done {
    (void)v; (void)f;
    NSString *what = type == WKMediaCaptureTypeCamera ? @"camera" : type == WKMediaCaptureTypeMicrophone ? @"microphone" : @"camera and microphone";
    NSString *which = [NSString stringWithFormat:@"%@ %@://%@:%ld", what, o.protocol, o.host, (long)o.port];
    if ([self.allowed containsObject:which]) return done(WKPermissionDecisionGrant);
    asks(self, @"capture", @{ @"host": o.host ?: @"", @"message": what }, ^(NSDictionary *d) {
        bool ok = [d[@"ok"] boolValue];
        if (ok) { if (!self.allowed) self.allowed = [NSMutableSet set]; [self.allowed addObject:which]; }
        done(ok ? WKPermissionDecisionGrant : WKPermissionDecisionDeny);
    });
}

// ---- Downloads ----

- (bool)coming { return _downloads.count > 0; }
- (bool)undownload:(int)n {
    for (NSValue *k in _downloads) {
        if ([_downloads[k][@"n"] intValue] != n) continue;
        // (cancelled, it says nothing more itself)
        WKDownload *d = _downloads[k][@"it"];
        NSString *path = _downloads[k][@"path"];
        [d cancel:^(NSData *r) { (void)r; [self over:d error:[NSError errorWithDomain:NSURLErrorDomain code:NSURLErrorCancelled userInfo:@{ NSLocalizedDescriptionKey: @"cancelled" }]]; unlink(path.fileSystemRepresentation); }];
        return true;
    }
    return false;
}

- (void)webView:(WKWebView *)v navigationAction:(WKNavigationAction *)a didBecomeDownload:(WKDownload *)d { (void)v; (void)a; d.delegate = self; }
- (void)webView:(WKWebView *)v navigationResponse:(WKNavigationResponse *)r didBecomeDownload:(WKDownload *)d { (void)v; (void)r; d.delegate = self; }
- (void)download:(WKDownload *)d decideDestinationUsingResponse:(NSURLResponse *)r suggestedFilename:(NSString *)name completionHandler:(void (^)(NSURL *))done {
    (void)r;
    NSString *at = downloads(), *path = [at stringByAppendingPathComponent:name];
    for (int i = 2; [NSFileManager.defaultManager fileExistsAtPath:path]; i++)
        path = [at stringByAppendingPathComponent:[NSString stringWithFormat:name.pathExtension.length ? @"%@ (%d).%@" : @"%@ (%d)", name.stringByDeletingPathExtension, i, name.pathExtension]];
    if (!_downloads) _downloads = [NSMutableDictionary dictionary];
    _downloads[[NSValue valueWithNonretainedObject:d]] = [@{ @"n": @(++g_download), @"name": path.lastPathComponent, @"path": path, @"progress": d.progress, @"it": d } mutableCopy];
    [d.progress addObserver:self forKeyPath:@"fractionCompleted" options:0 context:NULL];
    told(self, @"download", @{ @"n": @(g_download), @"name": path.lastPathComponent, @"path": path, @"part": @0 });
    stay_awake();
    done([NSURL fileURLWithPath:path]);
}
- (void)over:(WKDownload *)d error:(NSError *)e {
    NSValue *k = [NSValue valueWithNonretainedObject:d];
    NSMutableDictionary *was = _downloads[k];
    if (was) { [d.progress removeObserver:self forKeyPath:@"fractionCompleted"]; [_downloads removeObjectForKey:k]; }
    if (!self.coming) on_main(^{ [g_leaving removeObject:self]; stay_awake(); });
    told(self, @"download", @{ @"n": was[@"n"] ?: @0, @"name": was[@"name"] ?: @"", @"path": was[@"path"] ?: @"", @"done": @YES, @"error": e.localizedDescription ?: @"" });
}
- (void)downloadDidFinish:(WKDownload *)d { [self over:d error:nil]; }
- (void)download:(WKDownload *)d didFailWithError:(NSError *)e resumeData:(NSData *)r { (void)r; [self over:d error:e]; }
@end

// ---- Where it is ----

static void lay(Holder *h, NSRect r, NSRect clip, double radius) {
    NSView *over = h.superview;
    if (!over) return;
    NSRect in = NSIntersectionRect(r, clip);
    double tall = over.bounds.size.height;
    // (the window's content counts from its bottom)
    NSRect f = over.isFlipped ? in : NSMakeRect(in.origin.x, tall - NSMaxY(in), in.size.width, in.size.height);
    if (!NSEqualRects(h.frame, f)) h.frame = f;
    NSRect p = NSMakeRect(r.origin.x - in.origin.x, r.origin.y - in.origin.y, r.size.width, r.size.height);
    if (!NSEqualRects(h.page.frame, p)) h.page.frame = p;
    if (h.layer.cornerRadius != radius) h.layer.cornerRadius = radius;
}

static void seated(Holder *h, uint32_t window) {
    NSWindow *w = window_of(window);
    if (!w) return;
    h.hidden = YES;
    h.shown = false;
    h.n = window;
    [w.contentView addSubview:h positioned:NSWindowAbove relativeTo:drawing_of(w)];
}

static double scale_in(NSWindow *w) {
    // How many of the window's points one of the drawing's is: app.m's, by way of its seats.
    extern double app_scale(NSWindow *w);
    return app_scale(w);
}

// Twelve numbers a page, in sixteenths of a point: slot, shown, x, y, w, h, the clip's x, y, w, h (w < 0: none), the corners' radius, nothing.
void web_place(uint32_t window, const int32_t *n, size_t count) {
    if (!g_pages.count) return;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    // One drawn in another window than it was goes over to it, as it is.
    for (size_t i = 0; i + 12 <= count; i += 12) {
        Holder *h = n[i + 1] ? held((uint32_t)n[i]) : nil;
        if (h && (h.n != window || !h.superview)) seated(h, window);
    }
    for (Holder *h in g_pages.copy) {
        if (h.n != window) continue;
        const int32_t *mine = NULL;
        for (size_t i = 0; i + 12 <= count; i += 12) if (n[i] == (int32_t)h.slot && n[i + 1]) mine = n + i;
        if (!mine) {
            if (driven_unseen(h)) { driven_away(h); continue; }
            if (!h.isHidden) {
                NSWindow *w = h.window;
                bool had = web_focused(w) == h.page;
                h.hidden = YES;
                if (had) [w makeFirstResponder:drawing_of(w)];
            }
            h.shown = false;
            continue;
        }
        double k = scale_in(h.window) / 16.0;
        NSRect r = NSMakeRect(mine[2] * k, mine[3] * k, mine[4] * k, mine[5] * k);
        NSRect clip = mine[8] < 0 ? h.superview.bounds : NSMakeRect(mine[6] * k, mine[7] * k, mine[8] * k, mine[9] * k);
        // (on whole pixels: between two, a line of what's under it shows at its edge)
        double dots = h.window.backingScaleFactor ?: 2;
        r = NSMakeRect(round(r.origin.x * dots) / dots, round(r.origin.y * dots) / dots, 0, 0);
        r.size = NSMakeSize(round((mine[2] + mine[4]) * k * dots) / dots - r.origin.x, round((mine[3] + mine[5]) * k * dots) / dots - r.origin.y);
        NSSize room = h.superview.bounds.size;
        // Which way it goes as the window's widened, for a resize, when Blood isn't asked in time.
        if (h.shown && room.width != h.room.width) h.fixed = fabs((r.origin.x - h.at.origin.x) - (room.width - h.room.width)) < 1;
        else if (!h.shown) h.fixed = r.origin.x > room.width * 0.4;
        h.at = r;
        h.room = room;
        h.shown = true;
        lay(h, r, NSIntersectionRect(clip, h.superview.bounds), mine[10] * k);
        if (h.isHidden) h.hidden = NO;
    }
    [CATransaction commit];
}

// The window's being resized by hand: the Mac waits for no one then, so each goes the way it went last time.
static void resized(NSWindow *w) {
    if (!w.inLiveResize) return;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    for (Holder *h in g_pages) {
        if (h.window != w || h.isHidden || !h.superview) continue;
        NSSize now = h.superview.bounds.size;
        NSRect r = h.at;
        if (h.fixed) r.origin.x += now.width - h.room.width; else r.size.width += now.width - h.room.width;
        r.size.height += now.height - h.room.height;
        r.size.width = MAX(1, r.size.width);
        r.size.height = MAX(1, r.size.height);
        lay(h, r, h.superview.bounds, h.layer.cornerRadius);
    }
    [CATransaction commit];
}

static void gone(Holder *h) {
    let_go(h);
    [h watch:false];
    h.page.navigationDelegate = nil;
    h.page.UIDelegate = nil;
    [h.page.configuration.userContentController removeAllScriptMessageHandlers];
    [h.page stopLoading];
    NSWindow *w = h.window;
    if (web_focused(w) == h.page) [w makeFirstResponder:drawing_of(w)];
    [h removeFromSuperview];
    if (h.coming) { if (!g_leaving) g_leaving = [NSMutableArray array]; [g_leaving addObject:h]; }
    [g_pages removeObject:h];
}
// Its window's gone: it's kept, to be drawn in another or closed.
void web_forget(uint32_t window) { for (Holder *h in g_pages) if (h.n == window) { if (driven_unseen(h)) { driven_away(h); continue; } h.n = 0; [h removeFromSuperview]; } }

// ---- What's asked ----

static NSMutableDictionary<NSString *, WKWebsiteDataStore *> *g_passing;
static WKWebsiteDataStore *store_of(NSString *profile) {
    // (a test keeps nothing, and never opens a store the person's own browser may have)
    if ([profile isEqualToString:@"none"]) return WKWebsiteDataStore.nonPersistentDataStore;
    // (a private window's pages have one between them, gone with it)
    if (g_headless || g_quiet || [profile hasPrefix:@"private-"]) {
        if (!g_passing) g_passing = [NSMutableDictionary dictionary];
        if (!g_passing[profile ?: @""]) g_passing[profile ?: @""] = WKWebsiteDataStore.nonPersistentDataStore;
        return g_passing[profile ?: @""];
    }
    NSUUID *u = profile.length ? [[NSUUID alloc] initWithUUIDString:profile] : nil;
    if (!u) return WKWebsiteDataStore.defaultDataStore;
    if (@available(macOS 14.0, *)) return [WKWebsiteDataStore dataStoreForIdentifier:u];
    return WKWebsiteDataStore.defaultDataStore;
}

static NSString *tmp_file(NSString *ext) {
    return [NSTemporaryDirectory() stringByAppendingPathComponent:[@"baude-" stringByAppendingString:[NSUUID.UUID.UUIDString stringByAppendingPathExtension:ext]]];
}

static void go(Page *p, NSDictionary *d) {
    if ([d[@"html"] length]) { [p loadHTMLString:d[@"html"] baseURL:[d[@"url"] length] ? address_of(d[@"url"]) : nil]; return; }
    NSURL *u = address_of([d[@"url"] length] ? d[@"url"] : @"about:blank");
    if (u.isFileURL) [p loadFileURL:u allowingReadAccessToURL:u.URLByDeletingLastPathComponent]; else if (u) [p loadRequest:[NSURLRequest requestWithURL:u]];
}

static void begin(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        g_pages = [NSMutableArray array];
        g_asks = [NSMutableDictionary dictionary];
        g_askers = [NSMutableDictionary dictionary];
        [NSNotificationCenter.defaultCenter addObserverForName:NSWindowDidResizeNotification object:nil queue:nil usingBlock:^(NSNotification *n) { resized(n.object); }];
    });
}

// A picture of a page on another computer, read off this thread: the app draws it, so what's over a page there is over it here.
static void frame_in(uint32_t window, uint32_t slot, NSString *key, NSDictionary *d) {
    static dispatch_queue_t line;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ line = dispatch_queue_create("baude.frames", dispatch_queue_attr_make_with_qos_class(NULL, QOS_CLASS_USER_INTERACTIVE, 0)); });
    NSString *text = d[@"data"];
    dispatch_async(line, ^{ @autoreleasepool {
        NSData *bytes = text.length ? [[NSData alloc] initWithBase64EncodedString:text options:NSDataBase64DecodingIgnoreUnknownCharacters] : nil;
        CGImageSourceRef from = bytes ? CGImageSourceCreateWithData((__bridge CFDataRef)bytes, NULL) : NULL;
        CGImageRef i = from ? CGImageSourceCreateImageAtIndex(from, 0, NULL) : NULL;
        if (from) CFRelease(from);
        size_t w = i ? CGImageGetWidth(i) : 0, h = i ? CGImageGetHeight(i) : 0;
        if (!w || !h || w > 8192 || h > 8192) { if (i) CGImageRelease(i); return refuse(window, key, @"not a picture"); }
        NSMutableData *out = [NSMutableData dataWithLength:12 + w * h * 4];
        uint32_t *head = out.mutableBytes;
        head[0] = slot; head[1] = (uint32_t)w; head[2] = (uint32_t)h;
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef c = CGBitmapContextCreate(head + 3, w, h, 8, w * 4, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(space);
        if (c) { CGContextDrawImage(c, CGRectMake(0, 0, w, h), i); CGContextRelease(c); }
        CGImageRelease(i);
        say_bytes(window, SAY_PIXELS, @"", out.bytes, out.length, NULL);
        answer(window, key, nil);
    } });
}

static void open_page(uint32_t window, uint32_t slot, NSDictionary *d, Driven *by) {
    NSWindow *w = window_of(window);
    begin();
    WKWebViewConfiguration *c = [WKWebViewConfiguration new];
    c.websiteDataStore = store_of(d[@"profile"]);
    c.preferences.elementFullscreenEnabled = YES;
    c.mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeAudio;
    Holder *h = [[Holder alloc] initWithFrame:NSMakeRect(0, 0, 800, 600)];
    h.n = window;
    h.slot = slot;
    h.by = by;
    h.profile = d[@"profile"] ?: @"";
    h.keys = [NSSet setWithArray:d[@"keys"] ?: @[]];
    // (kept: WebKit lets a named world go, and what its scripts hold with it, once nobody holds it)
    h.world = [WKContentWorld worldWithName:@"baude"];
    for (NSDictionary *s in d[@"scripts"])
        [c.userContentController addUserScript:[[WKUserScript alloc] initWithSource:s[@"code"] ?: @"" injectionTime:[s[@"end"] boolValue] ? WKUserScriptInjectionTimeAtDocumentEnd : WKUserScriptInjectionTimeAtDocumentStart
                                                                   forMainFrameOnly:![s[@"frames"] boolValue] inContentWorld:[s[@"world"] isEqual:@"page"] ? WKContentWorld.pageWorld : h.world]];
    [c.userContentController addScriptMessageHandler:h contentWorld:h.world name:@"baude"];
    Page *p = [[Page alloc] initWithFrame:h.bounds configuration:c];
    p.navigationDelegate = h;
    p.UIDelegate = h;
    // (a test's windows are never in sight, and a page that knows it isn't draws nothing: with the screen locked its picture never came)
    SEL hidden = NSSelectorFromString(@"_setWindowOcclusionDetectionEnabled:");
    if (g_quiet && [p respondsToSelector:hidden]) ((void (*)(id, SEL, BOOL))[p methodForSelector:hidden])(p, hidden, NO);
    p.allowsBackForwardNavigationGestures = YES;
    p.allowsMagnification = YES;
    p.inspectable = YES;
    if ([d[@"agent"] length]) p.customUserAgent = d[@"agent"];
    h.page = p;
    h.wantsLayer = YES;
    h.layer.masksToBounds = YES;
    h.layer.backgroundColor = p.underPageBackgroundColor.CGColor;
    [h addSubview:p];
    // Nobody sees it until the drawing says where it goes.
    h.hidden = YES;
    [w.contentView addSubview:h positioned:NSWindowAbove relativeTo:drawing_of(w)];
    [g_pages addObject:h];
    [h watch:true];
    if ([d[@"block"] isEqual:@YES] || [d[@"block"] isEqual:@NO]) {
        SEL set = NSSelectorFromString(@"_setResourceLoadStatisticsEnabled:");
        if ([c.websiteDataStore respondsToSelector:set]) ((void (*)(id, SEL, BOOL))[c.websiteDataStore methodForSelector:set])(c.websiteDataStore, set, [d[@"block"] boolValue]);
    }
    go(p, d);
}

// The person's own Emission brought forward, at an address if there is one: the app that came with this one. Never the `emission` command, and in a test
// nothing's started.
static void own_app(uint32_t window, NSString *key, NSString *text) {
    note([@"! emission " stringByAppendingString:text ?: @""]);
    NSString *name = @"Emission Blood.app";
    NSURL *app = [NSBundle.mainBundle.bundleURL.URLByDeletingLastPathComponent URLByAppendingPathComponent:name], *u = text.length ? address_of(text) : nil;
    if (![app checkResourceIsReachableAndReturnError:nil]) return refuse(window, key, [NSString stringWithFormat:@"%@ isn't beside this app", name]);
    if (g_headless || g_quiet) return answer(window, key, nil);
    void (^done)(NSRunningApplication *, NSError *) = ^(NSRunningApplication *a, NSError *e) { (void)a; if (e) refuse(window, key, e.localizedDescription); else answer(window, key, nil); };
    NSWorkspaceOpenConfiguration *c = [NSWorkspaceOpenConfiguration configuration];
    if (u) [NSWorkspace.sharedWorkspace openURLs:@[u] withApplicationAtURL:app configuration:c completionHandler:done];
    else [NSWorkspace.sharedWorkspace openApplicationAtURL:app configuration:c completionHandler:done];
}

// How many of them could be: `done` once they're all in.
int cookies_put(WKHTTPCookieStore *s, NSArray *add, void (^done)(void)) {
    dispatch_group_t g = dispatch_group_create();
    int n = 0;
    for (NSDictionary *c in add) {
        NSMutableDictionary *p = [@{ NSHTTPCookieName: c[@"name"] ?: @"", NSHTTPCookieValue: c[@"value"] ?: @"", NSHTTPCookieDomain: c[@"domain"] ?: @"", NSHTTPCookiePath: [c[@"path"] length] ? c[@"path"] : @"/" } mutableCopy];
        if ([c[@"expires"] isKindOfClass:NSNumber.class]) p[NSHTTPCookieExpires] = [NSDate dateWithTimeIntervalSince1970:[c[@"expires"] doubleValue]];
        if ([c[@"secure"] boolValue]) p[NSHTTPCookieSecure] = @"TRUE";
        if ([c[@"http_only"] boolValue]) p[@"HttpOnly"] = @"TRUE";
        if ([c[@"same_site"] isKindOfClass:NSString.class]) p[NSHTTPCookieSameSitePolicy] = [c[@"same_site"] lowercaseString];
        NSHTTPCookie *made = [NSHTTPCookie cookieWithProperties:p];
        if (!made) continue;
        n++;
        dispatch_group_enter(g);
        [s setCookie:made completionHandler:^{ dispatch_group_leave(g); }];
    }
    dispatch_group_notify(g, dispatch_get_main_queue(), done);
    return n;
}

// (its closed pages let go of it a while after they're closed: asked again till they have)
static void forget_store(uint32_t window, NSString *key, NSUUID *u, int left) API_AVAILABLE(macos(14.0)) {
    [WKWebsiteDataStore removeDataStoreForIdentifier:u completionHandler:^(NSError *e) {
        if (!e) return answer(window, key, nil);
        if (left <= 0) return refuse(window, key, e.localizedDescription);
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 250 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{ forget_store(window, key, u, left - 1); });
    }];
}

// On paper, by the Mac's own window for it; in a test, as a file where downloads go.
static void print_page(uint32_t window, NSString *key, Holder *h, NSString *name) {
    NSPrintInfo *info = [NSPrintInfo.sharedPrintInfo copy];
    NSString *path = nil;
    if (g_quiet || g_headless) {
        path = [downloads() stringByAppendingPathComponent:@"printed.pdf"];
        info.jobDisposition = NSPrintSaveJob;
        info.dictionary[NSPrintJobSavingURL] = [NSURL fileURLWithPath:path];
    }
    NSPrintOperation *op = [h.page printOperationWithPrintInfo:info];
    op.jobTitle = name.length ? name : h.page.title;
    op.showsPrintPanel = op.showsProgressPanel = !path;
    // (WebKit's gives its pages no size of their own, and prints nothing then)
    op.view.frame = NSMakeRect(0, 0, info.paperSize.width, info.paperSize.height);
    [op runOperationModalForWindow:h.window delegate:nil didRunSelector:NULL contextInfo:NULL];
    answer(window, key, path ? @{ @"path": path } : nil);
}

static void page_does(uint32_t window, NSString *key, NSDictionary *d, Holder *h);

void web(uint32_t window, NSString *key, NSDictionary *d) {
    NSString *what = d[@"do"];
    if (lent_does(window, key, d)) return;
    if ([what isEqual:@"app"]) return own_app(window, key, d[@"url"]);
    if ([what isEqual:@"frame"]) return frame_in(window, [d[@"id"] unsignedIntValue], key, d);
    if (!window_of(window)) return refuse(window, key, @"no window to show a page in");
    if ([what isEqual:@"forget"]) {
        NSString *gone = d[@"profile"] ?: @"";
        route_forget(gone, store_of(gone));
        passwords_forget(gone);
        if (g_headless || g_quiet || g_passing[gone]) { [g_passing removeObjectForKey:gone]; return answer(window, key, nil); }
        NSUUID *u = [[NSUUID alloc] initWithUUIDString:d[@"profile"] ?: @""];
        if (!u) return refuse(window, key, @"no such profile");
        if (@available(macOS 14.0, *)) {
            forget_store(window, key, u, 20);
            return;
        }
        return refuse(window, key, @"needs macOS 14");
    }
    if ([what isEqual:@"reply"]) { answered(d[@"ask"] ?: @0, d); return answer(window, key, nil); }
    if ([what isEqual:@"bots"]) return bots(window, key);
    if ([what isEqual:@"exit"]) return route(window, key, d, store_of(d[@"profile"]));
    if ([what isEqual:@"cookies"]) {
        // (`sites`: only those, in full; else whose there are)
        NSSet *sites = d[@"sites"] ? [NSSet setWithArray:d[@"sites"]] : nil;
        [store_of(d[@"profile"]).httpCookieStore getAllCookies:^(NSArray<NSHTTPCookie *> *all) {
            NSMutableArray *of = [NSMutableArray array];
            for (NSHTTPCookie *c in all) {
                if (!sites) { [of addObject:c.domain]; continue; }
                if (![sites containsObject:c.domain]) continue;
                NSMutableDictionary *x = [@{ @"name": c.name, @"value": c.value, @"domain": c.domain, @"path": c.path, @"secure": @(c.isSecure), @"http_only": @(c.isHTTPOnly) } mutableCopy];
                if (c.expiresDate) x[@"expires"] = @((long long)c.expiresDate.timeIntervalSince1970);
                if (c.sameSitePolicy) x[@"same_site"] = c.sameSitePolicy;
                [of addObject:x];
            }
            if (!sites) return answer(window, key, @{ @"domains": of });
            cookies_to_bot(window, key, d, of);
        }];
        return;
    }
    if ([what isEqual:@"undownload"]) { for (Holder *h in [g_pages arrayByAddingObjectsFromArray:g_leaving ?: @[]]) if ([h undownload:[d[@"n"] intValue]]) break; return answer(window, key, nil); }
    Holder *mine = held([d[@"id"] unsignedIntValue]);
    if (sign_ins(window, key, d, mine.page, mine.world, store_of(d[@"profile"]).httpCookieStore)) return;
    uint32_t slot = [d[@"id"] unsignedIntValue];
    if ([what isEqual:@"open"]) {
        if (held(slot)) return refuse(window, key, @"there's one with that number");
        open_page(window, slot, d, driven_person(d[@"profile"]));
        return answer(window, key, nil);
    }
    page_does(window, key, d, held(slot));
}

// What's done on one page.
static void page_does(uint32_t window, NSString *key, NSDictionary *d, Holder *h) {
    NSString *what = d[@"do"];
    Page *p = h.page;
    if (!p) return refuse(window, key, @"no such page");
    if ([what isEqual:@"load"]) go(p, d);
    else if ([what isEqual:@"back"]) [p goBack];
    else if ([what isEqual:@"forward"]) [p goForward];
    else if ([what isEqual:@"reload"]) { if ([d[@"fresh"] boolValue]) [p reloadFromOrigin]; else [p reload]; }
    else if ([what isEqual:@"stop"]) [p stopLoading];
    else if ([what isEqual:@"focus"]) [h.window makeFirstResponder:p];
    else if ([what isEqual:@"blur"]) { if (web_focused(h.window) == p) [h.window makeFirstResponder:drawing_of(h.window)]; }
    else if ([what isEqual:@"close"]) gone(h);
    else if ([what isEqual:@"print"]) return print_page(window, key, h, d[@"name"]);
    else if ([what isEqual:@"zoom"]) p.pageZoom = [d[@"level"] doubleValue] ?: 1;
    else if ([what isEqual:@"tracking"]) {
        WKWebsiteDataStore *s = p.configuration.websiteDataStore;
        SEL set = NSSelectorFromString(@"_setResourceLoadStatisticsEnabled:");
        if ([s respondsToSelector:set]) ((void (*)(id, SEL, BOOL))[s methodForSelector:set])(s, set, [d[@"block"] boolValue]);
    } else if ([what isEqual:@"eval"]) {
        // (an exception's own words, over WebKit's "A JavaScript exception occurred")
        [p callAsyncJavaScript:d[@"code"] ?: @"" arguments:d[@"args"] inFrame:nil inContentWorld:[d[@"world"] isEqual:@"page"] ? WKContentWorld.pageWorld : h.world completionHandler:^(id x, NSError *e) {
            if (e) return refuse(window, key, e.userInfo[@"WKJavaScriptExceptionMessage"] ?: e.localizedDescription);
            answer(window, key, @{ @"value": x && [NSJSONSerialization isValidJSONObject:@[x]] ? x : NSNull.null });
        }];
        return;
    } else if ([what isEqual:@"shot"]) {
        WKSnapshotConfiguration *c = [WKSnapshotConfiguration new];
        double most = [d[@"width"] doubleValue];
        if (most > 0) c.snapshotWidth = @(MIN(most / (h.window.backingScaleFactor ?: 2), p.bounds.size.width));
        [p takeSnapshotWithConfiguration:c completionHandler:^(NSImage *i, NSError *e) {
            CGImageRef cg = [i CGImageForProposedRect:NULL context:nil hints:nil];
            if (!cg) return refuse(window, key, e.localizedDescription ?: @"no picture");
            NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithCGImage:cg];
            dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ @autoreleasepool {
                NSString *path = [d[@"path"] length] ? d[@"path"] : tmp_file(@"png");
                if (![[rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:path atomically:YES]) return refuse(window, key, @"the picture couldn't be written");
                answer(window, key, @{ @"path": path, @"w": @(rep.pixelsWide), @"h": @(rep.pixelsHigh) });
            } });
        }];
        return;
    } else if ([what isEqual:@"pdf"]) {
        [p createPDFWithConfiguration:nil completionHandler:^(NSData *data, NSError *e) {
            NSString *path = [d[@"path"] length] ? [d[@"path"] stringByExpandingTildeInPath] : tmp_file(@"pdf");
            if (!data || ![data writeToFile:path atomically:YES]) return refuse(window, key, e.localizedDescription ?: @"the PDF couldn't be written");
            answer(window, key, @{ @"path": path });
        }];
        return;
    } else if ([what isEqual:@"find"]) {
        WKFindConfiguration *c = [WKFindConfiguration new];
        c.backwards = [d[@"back"] boolValue];
        c.caseSensitive = [d[@"exact"] boolValue];
        [p findString:d[@"text"] ?: @"" withConfiguration:c completionHandler:^(WKFindResult *r) { answer(window, key, @{ @"found": @(r.matchFound) }); }];
        return;
    } else return refuse(window, key, [NSString stringWithFormat:@"a page can't %@", what]);
    answer(window, key, nil);
}

// A picture of a window: what was drawn, with its pages where they are.
// What the app draws over a page (a menu, a list, a dialog) is over it on the screen, in a layer of its own. In the drawing read back all that's
// under the page is one colour, its corner's: what isn't that is over it.
static void over_page(uint8_t *to, size_t row, const uint32_t *from, uint32_t wide, uint32_t tall, NSRect r) {
    size_t x0 = MAX(0, ceil(NSMinX(r))), x1 = MIN(wide, floor(NSMaxX(r))), y0 = MAX(0, ceil(tall - NSMaxY(r))), y1 = MIN(tall, floor(tall - NSMinY(r)));
    if (x0 + 8 >= x1 || y0 + 8 >= y1) return;
    uint32_t none = from[(y1 - 4) * wide + x0 + 4] & 0xFFFFFF;
    for (size_t y = y0; y < y1; y++) {
        uint32_t *line = (uint32_t *)(to + y * row);
        for (size_t x = x0; x < x1; x++) if ((from[y * wide + x] & 0xFFFFFF) != none) line[x] = from[y * wide + x];
    }
}

void native_shot(uint32_t window, const uint8_t *k, size_t kn, const uint8_t *to, size_t tn, const uint8_t *pixels, size_t n, uint32_t wide, uint32_t tall) {
    @autoreleasepool {
        NSString *key = [[NSString alloc] initWithBytes:k length:kn encoding:NSUTF8StringEncoding], *path = [[NSString alloc] initWithBytes:to length:tn encoding:NSUTF8StringEncoding];
        path = path.length ? path.stringByExpandingTildeInPath : tmp_file(@"png");
        if (!wide || !tall || n < (size_t)wide * tall * 4) return refuse(window, key, @"no picture");
        NSData *own = [NSData dataWithBytes:pixels length:(size_t)wide * tall * 4];
        CGDataProviderRef bytes = CGDataProviderCreateWithCFData((__bridge CFDataRef)own);
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGImageRef drawn = CGImageCreate(wide, tall, 8, 32, (size_t)wide * 4, space, kCGBitmapByteOrder32Little | (CGBitmapInfo)kCGImageAlphaNoneSkipFirst, bytes, NULL, false, kCGRenderingIntentDefault);
        CGDataProviderRelease(bytes);
        dispatch_group_t g = dispatch_group_create();
        NSMutableArray *pages = [NSMutableArray array];
        for (Holder *h in g_pages) {
            if (h.n != window || h.isHidden || !h.superview) continue;
            NSRect at = [h convertRect:h.bounds toView:h.superview];
            double k = wide / h.superview.bounds.size.width;
            at = NSMakeRect(at.origin.x * k, (h.superview.isFlipped ? h.superview.bounds.size.height - NSMaxY(at) : at.origin.y) * k, at.size.width * k, at.size.height * k);
            dispatch_group_enter(g);
            [h.page takeSnapshotWithConfiguration:nil completionHandler:^(NSImage *i, NSError *e) {
                (void)e;
                if (i) [pages addObject:@[i, [NSValue valueWithRect:at]]];
                dispatch_group_leave(g);
            }];
        }
        // (a page that waits on a question of its own gives no picture till it's answered: the rest is taken without it)
        __block bool made = false;
        void (^make)(void) = ^{
            if (made) return;
            made = true;
            NSArray *taken = [pages copy];
            dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ @autoreleasepool {
                CGContextRef c = CGBitmapContextCreate(NULL, wide, tall, 8, 0, space, kCGBitmapByteOrder32Little | (CGBitmapInfo)kCGImageAlphaNoneSkipFirst);
                CGContextDrawImage(c, CGRectMake(0, 0, wide, tall), drawn);
                for (NSArray *p in taken) {
                    CGImageRef cg = [p[0] CGImageForProposedRect:NULL context:nil hints:nil];
                    if (cg) { CGContextDrawImage(c, [p[1] rectValue], cg); over_page(CGBitmapContextGetData(c), CGBitmapContextGetBytesPerRow(c), own.bytes, wide, tall, [p[1] rectValue]); }
                }
                CGImageRef all = CGBitmapContextCreateImage(c);
                NSData *png = [[[NSBitmapImageRep alloc] initWithCGImage:all] representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
                CGImageRelease(all);
                CGContextRelease(c);
                CGImageRelease(drawn);
                CGColorSpaceRelease(space);
                if ([png writeToFile:path atomically:YES]) answer(window, key, @{ @"path": path }); else refuse(window, key, @"the picture couldn't be written");
            } });
        };
        dispatch_group_notify(g, dispatch_get_main_queue(), make);
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC), dispatch_get_main_queue(), make);
    }
}

#include "driven.m"
