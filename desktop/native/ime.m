// Typing as the Mac does it: composed text, the accents under a held key, dictation, the emoji panel and spelling, in a box Blood draws.
// Blood's view speaks the Mac's text input already, but knows neither what's written round the caret nor how to put text in another's place, and those
// questions are how accents, dictation and some keyboards work. Here they're answered from what kit.typing read in the frame just drawn, kept up with what
// the input method did since. What to do about them goes back as typed text with a mark before it (kit/edit/keys.blood).
#import "native.h"
#import <objc/runtime.h>

static const NSRange nowhere = { NSNotFound, 0 };
// The most of Blood's that goes in one piece.
#define PIECE 900
#define MARK "\xF4\x8F\xBF\xBD"

@interface Typing : NSObject {
  @public
    // What's round the caret. A place is counted from `base`, which is bytes of the box: right for any two asked of the same line.
    NSMutableString *text;
    uint64_t base, rev, size;
    NSRange picked, marked;
    bool spell, masked;
    uint64_t looked, asked;
    NSInteger tag;
}
@end
@implementation Typing
- (NSUInteger)unit:(uint64_t)byte { // of `text`, from bytes of it
    const char *s = text.UTF8String;
    size_t n = strlen(s);
    if (byte >= n) return text.length;
    return [[NSString alloc] initWithBytes:s length:byte encoding:NSUTF8StringEncoding].length;
}
- (uint64_t)byte:(NSUInteger)unit { return base + [[text substringToIndex:MIN(unit, text.length)] lengthOfBytesUsingEncoding:NSUTF8StringEncoding]; }
- (bool)holds:(NSRange)r { return r.location != NSNotFound && r.location >= base && NSMaxRange(r) <= base + text.length; }
- (void)put:(NSString *)s in:(NSRange)r {
    if (NSMaxRange(r) > text.length) return;
    [text replaceCharactersInRange:r withString:s];
    picked = NSMakeRange(r.location + s.length, 0);
}
@end

static char g_key;
static Typing *typing_of(id view) { return objc_getAssociatedObject(view, &g_key); }

static void (*blood_insert)(id, SEL, id, NSRange);
static void (*blood_mark)(id, SEL, id, NSRange, NSRange);
static void (*blood_unmark)(id, SEL);

static NSString *plain(id s) { return [s isKindOfClass:NSAttributedString.class] ? [s string] : [s description] ?: @""; }

static void typed(id view, NSString *s) {
    SEL how = @selector(insertText:replacementRange:);
    while ([s lengthOfBytesUsingEncoding:NSUTF8StringEncoding] > PIECE) {
        NSUInteger at = [s rangeOfComposedCharacterSequenceAtIndex:PIECE / 4].location;
        blood_insert(view, how, [s substringToIndex:at], nowhere);
        s = [s substringFromIndex:at];
    }
    blood_insert(view, how, s, nowhere);
}

static void insert(id view, SEL how, id string, NSRange instead) {
    (void)how;
    Typing *t = typing_of(view);
    NSString *s = plain(string);
    if (!t) return typed(view, s);
    bool in_marked = t->marked.length && instead.location != NSNotFound && instead.location >= t->base + t->marked.location && NSMaxRange(instead) <= t->base + NSMaxRange(t->marked);
    if (instead.location != NSNotFound && !in_marked && [t holds:instead]) {
        if (t->marked.length) blood_unmark(view, @selector(unmarkText));
        NSRange r = NSMakeRange(instead.location - t->base, instead.length);
        // (first what's taken away, so a long text can follow in pieces)
        NSString *head = [NSString stringWithFormat:@MARK "%llu,%llu" MARK, [t byte:r.location], [t byte:NSMaxRange(r)]];
        t->marked = NSMakeRange(0, 0);
        [t put:s in:r];
        if ([s lengthOfBytesUsingEncoding:NSUTF8StringEncoding] < PIECE) return blood_insert(view, how, [head stringByAppendingString:s], nowhere);
        blood_insert(view, how, head, nowhere);
        return typed(view, s);
    }
    [t put:s in:t->marked.length ? t->marked : t->picked];
    t->marked = NSMakeRange(0, 0);
    typed(view, s);
}

static void mark(id view, SEL how, id string, NSRange sel, NSRange instead) {
    Typing *t = typing_of(view);
    NSString *s = plain(string);
    if (t) {
        if (!t->marked.length && [t holds:instead] && s.length) {
            // Written text taken up again, to be composed anew.
            insert(view, @selector(insertText:replacementRange:), @"", instead);
        }
        NSRange r = t->marked.length ? t->marked : t->picked;
        [t put:s in:r];
        t->marked = NSMakeRange(r.location, s.length);
        if (sel.location != NSNotFound && NSMaxRange(sel) <= s.length) t->picked = NSMakeRange(r.location + sel.location, sel.length);
    }
    blood_mark(view, how, s, sel, nowhere);
}

static void unmark(id view, SEL how) {
    Typing *t = typing_of(view);
    // What was composed stays, as in any Mac text: Blood's own way of ending it drops it.
    if (t && t->marked.length) return insert(view, @selector(insertText:replacementRange:), [t->text substringWithRange:t->marked], nowhere);
    blood_unmark(view, how);
}

static NSRange picked(id view, SEL how) {
    (void)how;
    Typing *t = typing_of(view);
    return t ? NSMakeRange(t->base + t->picked.location, t->picked.length) : nowhere;
}
static NSRange marked(id view, SEL how) {
    (void)how;
    Typing *t = typing_of(view);
    return t && t->marked.length ? NSMakeRange(t->base + t->marked.location, t->marked.length) : nowhere;
}
static NSAttributedString *part_of(id view, SEL how, NSRange r, NSRange *actual) {
    (void)how;
    Typing *t = typing_of(view);
    if (actual) *actual = nowhere;
    if (!t || t->masked || r.location == NSNotFound) return nil;
    NSRange all = NSMakeRange(t->base, t->text.length), both = NSIntersectionRange(all, r);
    if (!both.length) return nil;
    NSRange in = [t->text rangeOfComposedCharacterSequencesForRange:NSMakeRange(both.location - t->base, both.length)];
    if (actual) *actual = NSMakeRange(t->base + in.location, in.length);
    return [[NSAttributedString alloc] initWithString:[t->text substringWithRange:in]];
}

static void swap(Class c, SEL s, IMP with, void *was) {
    Method m = class_getInstanceMethod(c, s);
    if (!m) return;
    IMP old = method_setImplementation(m, with);
    if (was) *(IMP *)was = old;
}
void ime_begin(Class view) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        swap(view, @selector(insertText:replacementRange:), (IMP)insert, &blood_insert);
        swap(view, @selector(setMarkedText:selectedRange:replacementRange:), (IMP)mark, &blood_mark);
        swap(view, @selector(unmarkText), (IMP)unmark, &blood_unmark);
        swap(view, @selector(selectedRange), (IMP)picked, NULL);
        swap(view, @selector(markedRange), (IMP)marked, NULL);
        swap(view, @selector(attributedSubstringForProposedRange:actualRange:), (IMP)part_of, NULL);
    });
}

// ---- Spelling ----

// What the text looked at last is in.
static NSString *g_language;

static uint64_t bytes_to(NSString *s, NSUInteger unit) { return [[s substringToIndex:unit] lengthOfBytesUsingEncoding:NSUTF8StringEncoding]; }

// One thing wrong as `Edit.spelt` reads it, or nil.
static NSString *slip(NSString *text, uint64_t base, NSRange r, bool grammar, NSArray *fixes) {
    if (!r.length || NSMaxRange(r) > text.length) return nil;
    NSMutableArray *few = [NSMutableArray array];
    for (NSString *f in fixes) if (few.count < 5 && f.length < 60 && [f rangeOfCharacterFromSet:[NSCharacterSet characterSetWithCharactersInString:@";|"]].location == NSNotFound) [few addObject:f];
    return [NSString stringWithFormat:@";%llu,%llu,%d,%@", base + bytes_to(text, r.location), base + bytes_to(text, NSMaxRange(r)), grammar, [few componentsJoinedByString:@"|"]];
}

// What the checker found goes to the box in as many pieces as it takes, each about a stretch of the text. What a word could be instead isn't in it:
// a guess holds the main thread up for 6 ms and more, and only a word's menu has them (`guesses`).
static void told(NSView *v, uint64_t rev, uint64_t size, uint64_t base, NSString *text, NSArray<NSTextCheckingResult *> *all) {
    Typing *t = v ? typing_of(v) : nil;
    if (!t || t->rev != rev || t->size != size || t->marked.length) return;
    NSMutableString *out = [NSMutableString string];
    __block uint64_t from = base;
    void (^flush)(uint64_t) = ^(uint64_t to) {
        blood_insert(v, @selector(insertText:replacementRange:), [NSString stringWithFormat:@MARK "~%llu,%llu,%llu,%llu%@" MARK, rev, size, from, to, out], nowhere);
        [out setString:@""];
        from = to;
    };
    void (^add)(NSRange, bool, NSArray *) = ^(NSRange r, bool grammar, NSArray *fixes) {
        NSString *one = slip(text, base, r, grammar, fixes);
        if (!one) return;
        [out appendString:one];
        if ([out lengthOfBytesUsingEncoding:NSUTF8StringEncoding] > 400) flush(base + bytes_to(text, NSMaxRange(r)));
    };
    for (NSTextCheckingResult *r in [all sortedArrayUsingComparator:^(NSTextCheckingResult *a, NSTextCheckingResult *b) { return a.range.location < b.range.location ? NSOrderedAscending : NSOrderedDescending; }]) {
        if (r.resultType == NSTextCheckingTypeSpelling) add(r.range, false, nil);
        else for (NSDictionary *d in r.grammarDetails) {
            NSRange in = [d[NSGrammarRange] rangeValue];
            add(NSMakeRange(r.range.location + in.location, in.length), true, d[NSGrammarCorrections]);
        }
    }
    flush(base + [text lengthOfBytesUsingEncoding:NSUTF8StringEncoding]);
}

static void spell(NSView *view, Typing *t) {
    if (!t->spell || t->masked || t->marked.length || t->looked == t->rev || t->asked == t->rev) return;
    t->asked = t->rev;
    uint64_t rev = t->rev;
    __weak NSView *weak = view;
    // (once the typing rests)
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 350 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
        NSView *v = weak;
        Typing *t = v ? typing_of(v) : nil;
        if (!t || t->rev != rev) return;
        t->asked = 0;
        if (t->marked.length || !t->text.length) return;
        t->looked = rev;
        NSString *text = [t->text copy];
        uint64_t base = t->base, size = t->size;
        if (!t->tag) t->tag = [NSSpellChecker uniqueSpellDocumentTag];
        NSInteger tag = t->tag;
        [NSSpellChecker.sharedSpellChecker requestCheckingOfString:text range:NSMakeRange(0, text.length) types:NSTextCheckingTypeSpelling | NSTextCheckingTypeGrammar options:nil
            inSpellDocumentWithTag:tag completionHandler:^(NSInteger n, NSArray<NSTextCheckingResult *> *all, NSOrthography *o, NSInteger words) {
                (void)n; (void)words;
                dispatch_async(dispatch_get_main_queue(), ^{ g_language = o.dominantLanguage; told(weak, rev, size, base, text, all); });
            }];
    });
}

// A whole page's, as it's opened: `said` has it in one piece.
void spelling(NSString *text, void (^said)(NSString *)) {
    static NSInteger tag;
    if (!tag) tag = [NSSpellChecker uniqueSpellDocumentTag];
    [NSSpellChecker.sharedSpellChecker requestCheckingOfString:text range:NSMakeRange(0, text.length) types:NSTextCheckingTypeSpelling | NSTextCheckingTypeGrammar options:nil
        inSpellDocumentWithTag:tag completionHandler:^(NSInteger n, NSArray<NSTextCheckingResult *> *all, NSOrthography *o, NSInteger words) {
            (void)n; (void)words;
            NSMutableString *out = [NSMutableString string];
            for (NSTextCheckingResult *r in all) {
                if (r.resultType == NSTextCheckingTypeSpelling) [out appendString:slip(text, 0, r.range, false, nil) ?: @""];
                else for (NSDictionary *d in r.grammarDetails) {
                    NSRange in = [d[NSGrammarRange] rangeValue];
                    [out appendString:slip(text, 0, NSMakeRange(r.range.location + in.location, in.length), true, d[NSGrammarCorrections]) ?: @""];
                }
            }
            dispatch_async(dispatch_get_main_queue(), ^{ g_language = o.dominantLanguage; said(out); });
        }];
}
// What the word from byte `from` to `to` of a line could be instead, as `spelling` says it; "" for a line that hasn't those.
NSString *guesses(NSString *line, uint64_t from, uint64_t to) {
    NSData *all = [line dataUsingEncoding:NSUTF8StringEncoding];
    if (from >= to || to > all.length) return @"";
    NSString *before = [[NSString alloc] initWithData:[all subdataWithRange:NSMakeRange(0, from)] encoding:NSUTF8StringEncoding];
    NSString *word = [[NSString alloc] initWithData:[all subdataWithRange:NSMakeRange(from, to - from)] encoding:NSUTF8StringEncoding];
    if (!before || !word) return @"";
    NSRange r = NSMakeRange(before.length, word.length);
    return slip(line, 0, r, false, [NSSpellChecker.sharedSpellChecker guessesForWordRange:r inString:line language:g_language inSpellDocumentWithTag:0]) ?: @"";
}

// ---- What Blood calls ----

// After every frame: the box that has the keys (n: rev, the box's size, base, from, to, marked from, marked to, 1 spelling | 2 a password), or none.
void native_typing(uint32_t window, const uint64_t *n, size_t count, const uint8_t *bytes, size_t size) {
    if (g_headless) return;
    @autoreleasepool {
        NSView *v = drawing_of(window_of(window));
        if (!v) return;
        ime_begin(v.class);
        ime_say(v, n, count, bytes, size);
    }
}
void ime_say(NSView *v, const uint64_t *n, size_t count, const uint8_t *bytes, size_t size) {
    Typing *t = typing_of(v);
    if (count < 8) {
        if (!t) return;
        objc_setAssociatedObject(v, &g_key, nil, OBJC_ASSOCIATION_RETAIN);
        // (a panel with its choices still open belongs to what was being composed)
        if (t->marked.length) blood_unmark(v, @selector(unmarkText));
        [v.inputContext discardMarkedText];
        return;
    }
    if (!t) { t = [Typing new]; objc_setAssociatedObject(v, &g_key, t, OBJC_ASSOCIATION_RETAIN); }
    NSString *text = [[NSString alloc] initWithBytes:bytes length:size encoding:NSUTF8StringEncoding] ?: @"";
    if (t->rev != n[0] || t->size != n[1] || t->base != n[2]) t->looked = 0;
    t->text = [text mutableCopy];
    t->rev = n[0]; t->size = n[1]; t->base = n[2];
    NSUInteger a = [t unit:n[3]], b = [t unit:n[4]], c = [t unit:n[5]], d = [t unit:n[6]];
    t->picked = NSMakeRange(a, b > a ? b - a : 0);
    t->marked = d > c ? NSMakeRange(c, d - c) : NSMakeRange(0, 0);
    t->spell = n[7] & 1;
    t->masked = n[7] & 2;
    spell(v, t);
}

// ⌃⌘Space opens the Mac's emoji and symbols, which then types into the box. A press anywhere ends what's being composed, and keeps it.
bool ime_takes(NSWindow *w, NSEvent *e) {
    if (e.type == NSEventTypeLeftMouseDown || e.type == NSEventTypeRightMouseDown) {
        NSView *v = drawing_of(w);
        Typing *t = typing_of(v);
        if (t && t->marked.length) { unmark(v, @selector(unmarkText)); [v.inputContext discardMarkedText]; }
        return false;
    }
    if (e.type != NSEventTypeKeyDown) return false;
    NSEventModifierFlags chord = e.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagControl | NSEventModifierFlagOption | NSEventModifierFlagShift);
    if (e.keyCode != 49 || chord != (NSEventModifierFlagCommand | NSEventModifierFlagControl) || !typing_of(drawing_of(w))) return false;
    if (!g_quiet) [NSApp orderFrontCharacterPalette:nil];
    return true;
}

// For the tests: what an input method would do. {"insert": TEXT, "mark": TEXT, "instead": [from, length] back from the caret, "end": true}
void ime_pretend(uint32_t window, NSDictionary *d) {
    NSView<NSTextInputClient> *v = (id)drawing_of(window_of(window));
    if (!v) return;
    NSRange at = v.selectedRange, instead = nowhere;
    if (d[@"instead"] && at.location != NSNotFound) instead = NSMakeRange(at.location - [d[@"instead"][0] unsignedIntegerValue], [d[@"instead"][1] unsignedIntegerValue]);
    if (d[@"mark"]) [v setMarkedText:d[@"mark"] selectedRange:NSMakeRange([d[@"mark"] length], 0) replacementRange:instead];
    if (d[@"insert"]) [v insertText:d[@"insert"] replacementRange:instead];
    if (d[@"end"]) [v unmarkText];
    NSRect r = [v convertRect:[v.window convertRectFromScreen:[v firstRectForCharacterRange:v.selectedRange actualRange:NULL]] fromView:nil];
    note([NSString stringWithFormat:@"ime: picked %@ marked %@ round [%@] at %.0f,%.0f %.0f high", NSStringFromRange(v.selectedRange), NSStringFromRange(v.markedRange),
        [v attributedSubstringForProposedRange:NSMakeRange(0, 1 << 20) actualRange:NULL].string ?: @"", r.origin.x, r.origin.y, r.size.height]);
}
