#ifndef BAUDE_EDGE_H
#define BAUDE_EDGE_H
#include <math.h>
#include <stdint.h>

// The app view, native input and Vulkan recorder all run on the same worker.
typedef struct {
    float x,y,w,h,amount;
    int32_t edge;
} EdgeBox;
extern _Thread_local EdgeBox edge_box;

typedef struct {
    int32_t x,y,w,h;
    float origin,height;
} EdgeBand;

static inline int edge_bands(EdgeBox box, int width, int height, EdgeBand out[5]) {
    if (!isfinite(box.amount) || box.amount == 0 || fabsf(box.amount) > .033f ||
        !(box.w > 0 && box.h > 0 && box.x >= 0 && box.y >= 0 &&
          box.x + box.w <= width+1 && box.y + box.h <= height+1)) return 0;
    int left = lroundf(box.x), right = lroundf(box.x+box.w);
    int top = lroundf(box.y), bottom = lroundf(box.y+box.h);
    if (bottom>height) bottom=height;
    if (right>width) right=width;
    if (bottom<=top || right<=left) return 0;
    int n = 0;
    if (top) out[n++] = (EdgeBand){0,0,width,top,0,height};
    if (bottom<height) out[n++] = (EdgeBand){0,bottom,width,height-bottom,0,height};
    if (left) out[n++] = (EdgeBand){0,top,left,bottom-top,0,height};
    if (right<width) out[n++] = (EdgeBand){right,top,width-right,bottom-top,0,height};
    // Keep the pulled edge fixed and stretch the existing instances inside its clip.
    float stretch = fabsf(box.amount);
    float anchor = box.amount > 0 ? top : bottom;
    out[n++] = (EdgeBand){left,top,right-left,bottom-top,-anchor*stretch,height*(1+stretch)};
    return n;
}
#endif
