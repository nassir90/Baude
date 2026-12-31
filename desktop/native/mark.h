// What marks a picture (mark.m) and a recording (reel.m).
#import "native.h"

typedef NS_ENUM(int, Tool) { CROP, PEN, ARROW, BOX, TEXT, LETTER };

// Where a point of a mark is from a time on, on a recording. Never changed once made: copies of a mark share them.
@interface Spot : NSObject
@property(readonly) double t;
@property(readonly) NSPoint p;
+ (Spot *)at:(double)t is:(NSPoint)p;
@end

@interface Stroke : NSObject <NSCopying>
@property Tool tool;
@property(strong) NSMutableArray<NSValue *> *at;
@property(copy) NSString *text;                         // (a text's words; a letter's name)
@property double wide;                                  // (a text's box: as wide as it may be, or as it was made by its edge)
@property bool sized;
@property double from, to;                              // (on a recording: when it's there, in seconds)
@property(copy) NSArray<Spot *> *head, *tail;           // (and how its first point moves, and its last: none, it stays)
- (NSRect)box;
- (void)draw;
@end

@interface MarkPanel : NSPanel
@end

@class Marking, NoteField;

@interface Marking : NSView <NSTextViewDelegate>
@property Tool tool;
@property bool numbers;                                 // (the letters tool puts 1, 2, 3)
@property NSRect part;                                  // (none yet: empty, and all of it goes)
@property(strong) NSMutableArray<Stroke *> *strokes;
@property(strong) NSMutableArray<NSArray<Stroke *> *> *past, *ahead;
@property(strong) Stroke *now;
@property NSPoint from;
@property NSRect was;
@property int pulls;                                    // (which edges a drag has hold of: 1 left, 2 right, 4 top, 8 bottom; 16 all of it; 0 a new one)
@property bool dragged, cropping;
@property(strong) Stroke *held;                         // (a text or letter that's pressed: moved, or a text made wider)
@property bool widening;
@property NSPoint heldAt;
@property double heldWide;
@property(strong) Stroke *chosen;                       // (a letter pressed: Delete takes it away)
@property(strong) Stroke *editing;                      // (the text that has the keys, its words as they were, and the field they're typed in)
@property(copy) NSString *before;
@property NSPoint beforeAt;
@property double beforeWide;
@property(strong) NoteField *field;
@property NSRange heard;                                // (what's being said into it, not yet whole)
@property(strong) NSArray<NSButton *> *tools;
@property(strong) NSButton *whole, *letters;
@property(strong) NSView *bar;
@property(copy) void (^done)(bool give);
@property(copy) void (^keys)(bool on);                  // (a text has the keys, or let them go: what's said goes there, or back)
- (void)leave;
- (void)readied:(void (^)(bool on))keys;
- (void)tooled;
- (void)takes:(Tool)t;
- (void)edit:(Stroke *)s;
- (void)remember;
- (void)undo;
- (void)redo;
- (NSArray *)notes;
- (void)drawMarks;
- (NSButton *)button:(NSString *)sign tip:(NSString *)tip tag:(int)tag;
// What a recording's says otherwise (reel.m): whether a mark's there now, that one was made, whether two are there at once, and its note.
- (bool)there:(Stroke *)s;
- (void)began:(Stroke *)s;
- (bool)with:(Stroke *)a at:(Stroke *)b;
- (NSDictionary *)noted:(Stroke *)s as:(NSDictionary *)d;
- (void)hear:(NSString *)t said:(bool)said;
- (NSPoint)inside:(NSEvent *)e;
- (NSString *)nextName;
- (void)pressed:(NSButton *)b;
@end

// (from its top left, as what's laid on it is)
@interface MarkGround : NSView
@end
// Over that screen, on every desktop; the one that's up, shown (or not, a test's), and gone again.
MarkPanel *mark_panel(NSScreen *on);
void mark_shown(MarkPanel *p, Marking *m, NSScreen *on, bool seen);
void mark_gone(void);
