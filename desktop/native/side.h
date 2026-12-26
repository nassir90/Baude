#import "native.h"

// Does it on AppKit's stack. True when it's done; false when it stopped on the way (side_yield), to go on with side_resume.
bool side_run(void (^job)(void));
bool side_resume(void);
// From there: our loop's turn, till it says go on.
void side_yield(void);
// This is it; it's in the middle of something.
bool side_there(void);
bool side_busy(void);
