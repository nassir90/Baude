// Which files the faces are, by Fontconfig. (../native/more.m's half of it, for Linux.) What draws takes a file's path, or a PostScript name where
// the face isn't its file's first.
#include "native.h"
#include <fontconfig/fontconfig.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <unistd.h>
#include <dirent.h>

static FcConfig *config(void) {
    static FcConfig *c;
    if (!c) { FcInit(); c = FcConfigReference(NULL); }
    return c;
}

// The families a name stands for here: itself, unless it's one of Fontconfig's own (sans-serif, monospace).
static char *family_of(const char *name) {
    FcPattern *p = FcPatternCreate();
    FcPatternAddString(p, FC_FAMILY, (const FcChar8 *)name);
    FcPatternAddBool(p, FC_COLOR, FcFalse);
    FcConfigSubstitute(config(), p, FcMatchPattern);
    FcDefaultSubstitute(p);
    FcResult r;
    FcPattern *m = FcFontMatch(config(), p, &r);
    FcChar8 *got = NULL;
    char *out = m && FcPatternGetString(m, FC_FAMILY, 0, &got) == FcResultMatch ? strdup((char *)got) : NULL;
    if (m) FcPatternDestroy(m);
    FcPatternDestroy(p);
    return out;
}

static char *spec_of(FcPattern *f) {
    FcChar8 *file = NULL, *name = NULL;
    int index = 0;
    FcPatternGetInteger(f, FC_INDEX, 0, &index);
    if (index && FcPatternGetString(f, FC_POSTSCRIPT_NAME, 0, &name) == FcResultMatch) return strdup((char *)name);
    return FcPatternGetString(f, FC_FILE, 0, &file) == FcResultMatch ? strdup((char *)file) : NULL;
}

// How far a face is from what's wanted: its weight as CSS counts it, slanted or not, as wide as usual.
static double off_by(FcPattern *f, double weight, bool slanted) {
    double w = FC_WEIGHT_REGULAR;
    int slant = 0, width = FC_WIDTH_NORMAL;
    if (FcPatternGetDouble(f, FC_WEIGHT, 0, &w) == FcResultTypeMismatch) return 1e6;   // (all its weights at once: its instances are there too)
    FcPatternGetInteger(f, FC_SLANT, 0, &slant);
    FcPatternGetInteger(f, FC_WIDTH, 0, &width);
    double is = FcWeightToOpenTypeDouble(w);
    return (is > weight ? is - weight : weight - is) + (width != FC_WIDTH_NORMAL ? 2000 : 0) + ((slant != FC_SLANT_ROMAN) != slanted ? 4000 : 0);
}
static char *best(FcFontSet *all, double weight, bool slanted) {
    FcPattern *at = NULL;
    double off = 1e6;
    for (int i = 0; all && i < all->nfont; i++) { double o = off_by(all->fonts[i], weight, slanted); if (o < off) { off = o; at = all->fonts[i]; } }
    return at ? spec_of(at) : NULL;
}
static FcFontSet *faces_of(const char *family) {
    FcPattern *p = FcPatternCreate();
    FcPatternAddString(p, FC_FAMILY, (const FcChar8 *)family);
    FcObjectSet *o = FcObjectSetBuild(FC_FAMILY, FC_FILE, FC_INDEX, FC_WEIGHT, FC_SLANT, FC_WIDTH, FC_POSTSCRIPT_NAME, (char *)NULL);
    FcFontSet *all = FcFontList(config(), p, o);
    FcObjectSetDestroy(o);
    FcPatternDestroy(p);
    return all;
}
// The code fonts that come with the app: a family's folder is its name without spaces.
static FcFontSet *in_folder(const char *folder) {
    FcFontSet *all = FcFontSetCreate();
    FcStrSet *dirs = FcStrSetCreate();
    DIR *d = opendir(folder);
    for (struct dirent *e; d && (e = readdir(d));) {
        size_t n = strlen(e->d_name);
        if (n < 5 || (strcasecmp(e->d_name + n - 4, ".ttf") && strcasecmp(e->d_name + n - 4, ".otf"))) continue;
        char *path = strf("%s/%s", folder, e->d_name);
        FcFileScan(all, dirs, NULL, NULL, (FcChar8 *)path, FcTrue);
        free(path);
    }
    if (d) closedir(d);
    FcStrSetDestroy(dirs);
    return all;
}

static uint64_t give(Text *t, uint8_t *out, size_t room) {
    uint64_t n = t->n > room ? 0 : t->n;
    if (n) memcpy(out, t->p, n);
    free(t->p);
    return n;
}

// The plain, bold and slanted faces of a family, a line each; the plain one again for what it hasn't got. Nothing where there's no such family.
uint64_t native_faces(const uint8_t *p, size_t n, uint8_t *out, size_t room) {
    char *name = strndup(n ? (const char *)p : "", n);
    char *flat = strdup(name), *to = flat;
    for (char *at = name; *at; at++) if (*at != ' ' && *at != '/' && *at != '.') *to++ = *at;
    *to = 0;
    char *in = strf("fonts/%s", flat), *folder = came_with(in);
    FcFontSet *all = *flat ? in_folder(folder) : NULL;
    if (!all || !all->nfont) { if (all) FcFontSetDestroy(all); all = faces_of(name); }
    Text t = { 0 };
    char *plain = best(all, 400, false);
    for (int i = 0; plain && i < 3; i++) {
        char *one = i ? best(all, i == 1 ? 700 : 400, i == 2) : strdup(plain);
        putf(&t, "%s%s", i ? "\n" : "", one ? one : plain);
        free(one);
    }
    free(plain); free(name); free(flat); free(in); free(folder);
    if (all) FcFontSetDestroy(all);
    return give(&t, out, room);
}

// The desktop's own faces for words (what it says, else Fontconfig's): regular, medium, semibold, bold, slanted, bold slanted; then its
// terminal's plain, bold, slanted and bold slanted.
char *desk_font(void);
uint64_t native_system_faces(uint8_t *out, size_t room) {
    static const double WEIGHTS[6] = { 400, 500, 600, 700, 400, 700 };
    Text t = { 0 };
    char *said = desk_font(), *family = NULL;
    for (int which = 0; which < 2; which++) {
        FcFontSet *all = NULL;
        if (!which && said) { all = faces_of(said); if (!all->nfont) { FcFontSetDestroy(all); all = NULL; } }
        if (!all) { family = family_of(which ? "monospace" : "sans-serif"); all = faces_of(family ? family : "DejaVu Sans"); }
        char *plain = best(all, 400, false);
        for (int i = 0; i < (which ? 4 : 6); i++) {
            char *one = which ? best(all, i & 1 ? 700 : 400, i > 1) : best(all, WEIGHTS[i], i > 3);
            putf(&t, "%s\n", one ? one : plain ? plain : "");
            free(one);
        }
        free(plain); free(family);
        family = NULL;
        FcFontSetDestroy(all);
    }
    free(said);
    return give(&t, out, room);
}

// A theme's fonts, from the files in what the app says ({"id", "theme":[{"for", "weight", "files":[base64…]}]}): kept in the app's folder.
// A line for each: what it's for, then its regular, medium, semibold, bold, slanted and bold slanted faces.
uint64_t native_theme_faces(const uint8_t *p, size_t n, uint8_t *out, size_t room) {
    J *d = json_read(p, n);
    char mine[13] = "";
    size_t k = 0;
    for (const char *c = j_str(d, "id"); *c && k < 12; c++) if (strchr("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789", *c)) mine[k++] = *c;
    char *folder = own_file("theme-fonts");
    make_folder(folder);
    // (the last theme's go: this one's are all there's use for)
    DIR *dir = opendir(folder);
    for (struct dirent *e; dir && (e = readdir(dir));) {
        size_t len = strlen(e->d_name);
        if (len < 5 || strcmp(e->d_name + len - 4, ".ttf") || (k && !strncmp(e->d_name, mine, k))) continue;
        char *path = strf("%s/%s", folder, e->d_name);
        unlink(path);
        free(path);
    }
    if (dir) closedir(dir);
    Text t = { 0 };
    int count = 0;
    J *theme = j_at(d, "theme");
    for (J *one = theme && k ? theme->kids : NULL; one; one = one->next) {
        FcFontSet *all = FcFontSetCreate();
        FcStrSet *dirs = FcStrSetCreate();
        J *files = j_at(one, "files");
        for (J *f = files ? files->kids : NULL; f; f = f->next) {
            size_t len = 0;
            uint8_t *b = f->kind == J_STR ? unbase64(f->s, f->len, &len) : NULL;
            char *path = strf("%s/%s-%d.ttf", folder, mine, count++);
            if (len && (!access(path, F_OK) || !write_whole(path, b, len, 0600))) FcFileScan(all, dirs, NULL, NULL, (FcChar8 *)path, FcTrue);
            free(path);
            free(b);
        }
        if (all->nfont) {
            double plain = j_num(one, "weight");
            if (plain <= 0) plain = 400;
            putf(&t, "%s%s", t.n ? "\n" : "", j_str(one, "for"));
            for (int i = 0; i < 6; i++) { char *s = best(all, i == 0 || i == 4 ? plain : i == 1 ? 500 : i == 2 ? 600 : 700, i > 3); putf(&t, "\t%s", s ? s : ""); free(s); }
        }
        FcStrSetDestroy(dirs);
        FcFontSetDestroy(all);
    }
    free(folder);
    json_free(d);
    return give(&t, out, room);
}
