// Emission's sign-ins: a profile's passwords, kept locked with a key that's in the person's keychain, and what's brought in from another browser of theirs on
// this computer when they ask for it. A password is never told to the app, its log or a page's script but the one it's filled in on.
#import "native.h"
#import <sys/stat.h>
#import <CommonCrypto/CommonCrypto.h>
#import <Security/Security.h>
#import <dlfcn.h>
#import <sqlite3.h>

static NSString *const LOCKED = @"Could not unlock this profile’s password vault";
static NSString *const FORMAT = @"Choose a Chrome or Firefox CSV with url, username and password columns";
typedef NSMutableDictionary<NSString *, NSMutableDictionary<NSString *, NSString *> *> Vault;

static dispatch_queue_t line(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.sign-ins", DISPATCH_QUEUE_SERIAL); });
    return q;
}

// Whose site a password's for: https only, and no name in the address.
static NSString *origin_of(NSString *address) {
    NSURLComponents *u = [NSURLComponents componentsWithString:[address stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet] ?: @""];
    if (![u.scheme.lowercaseString isEqualToString:@"https"] || !u.host.length || u.user || u.password) return nil;
    NSString *host = u.percentEncodedHost.lowercaseString;
    return u.port && u.port.intValue != 443 ? [NSString stringWithFormat:@"https://%@:%@", host, u.port] : [@"https://" stringByAppendingString:host];
}

// ---- The vault: 16 bytes to begin with, 32 that say it's whole, then the rest, by AES-256 and HMAC-SHA-256 with a key of 64 bytes.

static NSString *vault_path(NSString *profile) {
    NSUUID *u = [[NSUUID alloc] initWithUUIDString:profile ?: @""];
    return u ? own_file([NSString stringWithFormat:@"passwords/%@.vault", u.UUIDString.lowercaseString]) : nil;
}

static NSData *vault_key(NSString *profile, bool make) {
    // (a test's own: it never comes near the person's keychain)
    if (g_quiet || g_headless) {
        NSMutableData *k = [NSMutableData dataWithLength:64];
        NSData *from = [profile.lowercaseString dataUsingEncoding:NSUTF8StringEncoding];
        CC_SHA512(from.bytes, (CC_LONG)from.length, k.mutableBytes);
        return k;
    }
    NSDictionary *which = @{ (id)kSecClass: (id)kSecClassGenericPassword, (id)kSecAttrService: @"dev.baude.EmissionBlood.passwords", (id)kSecAttrAccount: profile.lowercaseString };
    NSMutableDictionary *ask = [which mutableCopy];
    ask[(id)kSecReturnData] = @YES;
    CFTypeRef got = NULL;
    OSStatus s = SecItemCopyMatching((CFDictionaryRef)ask, &got);
    if (s == errSecSuccess) { NSData *k = CFBridgingRelease(got); return k.length == 64 ? k : nil; }
    if (s != errSecItemNotFound || !make) return nil;
    NSMutableData *k = [NSMutableData dataWithLength:64];
    if (SecRandomCopyBytes(kSecRandomDefault, k.length, k.mutableBytes)) return nil;
    NSMutableDictionary *add = [which mutableCopy];
    add[(id)kSecValueData] = k;
    add[(id)kSecAttrLabel] = @"Emission passwords";
    return SecItemAdd((CFDictionaryRef)add, NULL) == errSecSuccess ? k : nil;
}

static NSData *aes(CCOperation how, NSData *key, const void *iv, const void *in, size_t n) {
    NSMutableData *out = [NSMutableData dataWithLength:n + kCCBlockSizeAES128];
    size_t made = 0;
    if (CCCrypt(how, kCCAlgorithmAES, kCCOptionPKCS7Padding, key.bytes, key.length, iv, in, n, out.mutableBytes, out.length, &made)) return nil;
    out.length = made;
    return out;
}

static void sealed(NSData *key, const uint8_t *iv, NSData *shut, uint8_t out[CC_SHA256_DIGEST_LENGTH]) {
    CCHmacContext c;
    CCHmacInit(&c, kCCHmacAlgSHA256, (const uint8_t *)key.bytes + 32, 32);
    CCHmacUpdate(&c, iv, 16);
    CCHmacUpdate(&c, shut.bytes, shut.length);
    CCHmacFinal(&c, out);
}

static Vault *vault_open(NSString *profile, bool make, NSData **key, NSString **why) {
    NSString *path = vault_path(profile);
    bool there = path && [NSFileManager.defaultManager fileExistsAtPath:path];
    if (!path) { *why = LOCKED; return nil; }
    if (!there && !make) { *why = @"No imported passwords in this profile"; return nil; }
    NSData *k = vault_key(profile, !there);
    if (!k) { *why = LOCKED; return nil; }
    if (key) *key = k;
    if (!there) return [NSMutableDictionary dictionary];
    NSData *all = [NSData dataWithContentsOfFile:path];
    if (all.length < 48) { *why = LOCKED; return nil; }
    const uint8_t *b = all.bytes;
    NSData *shut = [all subdataWithRange:NSMakeRange(48, all.length - 48)];
    uint8_t mac[CC_SHA256_DIGEST_LENGTH];
    sealed(k, b, shut, mac);
    if (timingsafe_bcmp(mac, b + 16, sizeof mac)) { *why = LOCKED; return nil; }
    NSData *plain = aes(kCCDecrypt, [k subdataWithRange:NSMakeRange(0, 32)], b, shut.bytes, shut.length);
    Vault *v = plain ? [NSJSONSerialization JSONObjectWithData:plain options:NSJSONReadingMutableContainers error:nil] : nil;
    if (![v isKindOfClass:NSDictionary.class]) { *why = LOCKED; return nil; }
    return v;
}

// How many were added, or -1 with why not.
static NSInteger vault_add(NSString *profile, Vault *add, NSString **why) {
    NSInteger n = 0;
    for (NSString *site in add) n += add[site].count;
    if (!n) return 0;
    NSData *key = nil;
    Vault *v = vault_open(profile, true, &key, why);
    if (!v) return -1;
    for (NSString *site in add) { if (!v[site]) v[site] = [NSMutableDictionary dictionary]; [v[site] addEntriesFromDictionary:add[site]]; }
    uint8_t iv[16], mac[CC_SHA256_DIGEST_LENGTH];
    NSData *plain = [NSJSONSerialization dataWithJSONObject:v options:0 error:nil];
    NSData *shut = SecRandomCopyBytes(kSecRandomDefault, sizeof iv, iv) ? nil : aes(kCCEncrypt, [key subdataWithRange:NSMakeRange(0, 32)], iv, plain.bytes, plain.length);
    if (!shut) { *why = @"Cannot save passwords"; return -1; }
    sealed(key, iv, shut, mac);
    NSMutableData *all = [NSMutableData dataWithBytes:iv length:sizeof iv];
    [all appendBytes:mac length:sizeof mac];
    [all appendData:shut];
    NSString *path = vault_path(profile);
    [NSFileManager.defaultManager createDirectoryAtPath:path.stringByDeletingLastPathComponent withIntermediateDirectories:YES attributes:@{ NSFilePosixPermissions: @0700 } error:nil];
    if (![all writeToFile:path options:NSDataWritingAtomic error:nil]) { *why = @"Cannot save passwords"; return -1; }
    chmod(path.fileSystemRepresentation, 0600);
    return n;
}

void passwords_forget(NSString *profile) {
    NSString *path = vault_path(profile);
    if (path) dispatch_async(line(), ^{ unlink(path.fileSystemRepresentation); });
    if (g_quiet || g_headless || !path) return;
    SecItemDelete((CFDictionaryRef)@{ (id)kSecClass: (id)kSecClassGenericPassword, (id)kSecAttrService: @"dev.baude.EmissionBlood.passwords", (id)kSecAttrAccount: profile.lowercaseString });
}

static bool put(Vault *v, NSString *site, NSString *user, NSString *password) {
    if (!v[site]) v[site] = [NSMutableDictionary dictionary];
    bool had = v[site][user ?: @""] != nil;
    v[site][user ?: @""] = password;
    return !had;
}

// ---- A file of them, as Chrome and Firefox write it

static NSArray<NSArray<NSString *> *> *rows_of(NSString *text) {
    NSMutableArray *rows = [NSMutableArray array], *row = [NSMutableArray array];
    NSMutableString *cell = [NSMutableString string];
    bool in = false, any = false;
    NSUInteger n = text.length;
    unichar *c = malloc((n + 1) * sizeof *c);
    [text getCharacters:c range:NSMakeRange(0, n)];
    NSUInteger from = 0;
#define TAKE(to) do { if ((to) > from) [cell appendString:[NSString stringWithCharacters:c + from length:(to) - from]]; } while (0)
    for (NSUInteger i = 0; i <= n; i++) {
        if (in) {
            if (i == n) { free(c); return nil; }
            if (c[i] != '"') continue;
            TAKE(i);
            if (i + 1 < n && c[i + 1] == '"') { [cell appendString:@"\""]; i++; } else in = false;
            from = i + 1;
            continue;
        }
        if (i < n && c[i] == '"' && !cell.length && from == i) { in = any = true; from = i + 1; continue; }
        if (i < n && c[i] != ',' && c[i] != '\n' && c[i] != '\r') continue;
        TAKE(i);
        bool last = i == n || c[i] != ',';
        if (last && !row.count && !cell.length && !any) { from = i + 1; continue; }
        [row addObject:[cell copy]];
        [cell setString:@""];
        any = false;
        if (last) { [rows addObject:row]; row = [NSMutableArray array]; }
        from = i + 1;
    }
#undef TAKE
    free(c);
    return rows;
}

static void from_csv(uint32_t window, NSString *key, NSDictionary *d) {
    NSNumber *size = [NSFileManager.defaultManager attributesOfItemAtPath:d[@"path"] ?: @"" error:nil][NSFileSize];
    if (size.longLongValue > 16 * 1024 * 1024) return refuse(window, key, @"Choose an export smaller than 16 MiB");
    NSData *all = [NSData dataWithContentsOfFile:d[@"path"] ?: @""];
    if (!all) return refuse(window, key, @"Cannot read the selected file");
    NSString *text = [[NSString alloc] initWithData:all encoding:NSUTF8StringEncoding];
    if ([text hasPrefix:@"\uFEFF"]) text = [text substringFromIndex:1];
    NSArray<NSArray<NSString *> *> *rows = text ? rows_of(text) : nil;
    NSInteger at[3] = { -1, -1, -1 };
    NSArray *names = @[@"url", @"username", @"password"];
    for (NSUInteger i = 0; i < rows.firstObject.count; i++) {
        NSUInteger k = [names indexOfObject:[rows[0][i] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet].lowercaseString];
        if (k != NSNotFound && at[k] < 0) at[k] = (NSInteger)i;
    }
    if (at[0] < 0 || at[1] < 0 || at[2] < 0) return refuse(window, key, FORMAT);
    Vault *add = [NSMutableDictionary dictionary];
    int skipped = 0;
    for (NSUInteger r = 1; r < rows.count; r++) {
        if (rows[r].count != rows[0].count) return refuse(window, key, FORMAT);
        NSString *site = origin_of(rows[r][(NSUInteger)at[0]]), *word = rows[r][(NSUInteger)at[2]];
        if (!site || !word.length || !put(add, site, rows[r][(NSUInteger)at[1]], word)) skipped++;
    }
    if (!add.count) return refuse(window, key, @"No HTTPS passwords found in this export");
    NSString *why = nil;
    NSInteger n = vault_add(d[@"profile"], add, &why);
    if (n < 0) return refuse(window, key, why);
    answer(window, key, @{ @"count": @(n), @"skipped": @(skipped) });
}

// ---- Another browser's

static NSString *home(void) {
    if (!g_quiet && !g_headless) return NSHomeDirectory();
    return NSProcessInfo.processInfo.environment[@"HOME"] ?: @"/nowhere";
}

// Whose there are, by their names; nothing secret's read.
static void browsers(uint32_t window, NSString *key) {
    NSFileManager *f = NSFileManager.defaultManager;
    NSString *up = [home() stringByAppendingPathComponent:@"Library/Application Support"];
    NSMutableArray<NSDictionary *> *found = [NSMutableArray array];
    for (NSArray *b in @[@[@"Chrome", @"Google/Chrome"], @[@"Chromium", @"Chromium"], @[@"Brave", @"BraveSoftware/Brave-Browser"], @[@"Microsoft Edge", @"Microsoft Edge"]]) {
        NSString *root = [up stringByAppendingPathComponent:b[1]];
        NSData *state = [NSData dataWithContentsOfFile:[root stringByAppendingPathComponent:@"Local State"]];
        id names = state ? [NSJSONSerialization JSONObjectWithData:state options:0 error:nil] : nil;
        for (NSString *k in @[@"profile", @"info_cache"]) names = [names isKindOfClass:NSDictionary.class] ? names[k] : nil;
        for (NSString *folder in [f contentsOfDirectoryAtPath:root error:nil]) {
            if (![folder isEqualToString:@"Default"] && ![folder hasPrefix:@"Profile "]) continue;
            NSString *at = [root stringByAppendingPathComponent:folder];
            bool any = false;
            for (NSString *x in @[@"Cookies", @"Network/Cookies", @"Login Data"]) any |= [f fileExistsAtPath:[at stringByAppendingPathComponent:x]];
            if (!any) continue;
            id mine = [names isKindOfClass:NSDictionary.class] ? names[folder] : nil;
            id name = [mine isKindOfClass:NSDictionary.class] ? mine[@"name"] : nil;
            [found addObject:@{ @"browser": b[0], @"name": [name isKindOfClass:NSString.class] ? name : folder, @"path": at, @"firefox": @NO }];
        }
    }
    NSString *root = [up stringByAppendingPathComponent:@"Firefox"];
    NSString *ini = [NSString stringWithContentsOfFile:[root stringByAppendingPathComponent:@"profiles.ini"] encoding:NSUTF8StringEncoding error:nil];
    NSMutableDictionary *part = [NSMutableDictionary dictionary];
    bool mine = false;
    for (NSString *raw in [[ini ?: @"" stringByAppendingString:@"\n[End]"] componentsSeparatedByString:@"\n"]) {
        NSString *l = [raw stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
        NSRange eq = [l rangeOfString:@"="];
        if ([l hasPrefix:@"["]) {
            NSString *p = part[@"Path"];
            if (mine && p.length) {
                NSString *at = [part[@"IsRelative"] isEqual:@"0"] ? p : [root stringByAppendingPathComponent:p];
                BOOL folder = NO;
                if ([f fileExistsAtPath:at isDirectory:&folder] && folder) [found addObject:@{ @"browser": @"Firefox", @"name": part[@"Name"] ?: @"Default", @"path": at, @"firefox": @YES }];
            }
            [part removeAllObjects];
            mine = [l hasPrefix:@"[Profile"];
        } else if (eq.length) part[[[l substringToIndex:eq.location] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet]] = [[l substringFromIndex:eq.location + 1] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
    }
    [found sortUsingComparator:^(NSDictionary *a, NSDictionary *b) {
        return [[NSString stringWithFormat:@"%@ — %@", a[@"browser"], a[@"name"]] caseInsensitiveCompare:[NSString stringWithFormat:@"%@ — %@", b[@"browser"], b[@"name"]]];
    }];
    answer(window, key, @{ @"profiles": found });
}

static sqlite3 *database(NSString *path) {
    sqlite3 *db = NULL;
    if (sqlite3_open_v2(path.fileSystemRepresentation, &db, SQLITE_OPEN_READONLY, NULL)) { sqlite3_close(db); return NULL; }
    sqlite3_busy_timeout(db, 3000);
    return db;
}
static NSString *text_at(sqlite3_stmt *q, int i) { const unsigned char *t = sqlite3_column_text(q, i); return t ? @((const char *)t) ?: @"" : @""; }
static NSData *blob_at(sqlite3_stmt *q, int i) { return [NSData dataWithBytes:sqlite3_column_blob(q, i) ?: (const void *)"" length:(NSUInteger)sqlite3_column_bytes(q, i)]; }

// What Chrome locks its own with: a password of its in the keychain, which the Mac asks the person about.
static NSData *chrome_key(NSString *browser, NSString **why) {
    NSData *word = nil;
    if (g_quiet || g_headless) word = [NSProcessInfo.processInfo.environment[@"BAUDE_CHROME_KEY"] dataUsingEncoding:NSUTF8StringEncoding];
    else {
        CFTypeRef got = NULL;
        if (!SecItemCopyMatching((CFDictionaryRef)@{ (id)kSecClass: (id)kSecClassGenericPassword, (id)kSecAttrService: [browser stringByAppendingString:@" Safe Storage"], (id)kSecAttrAccount: browser, (id)kSecReturnData: @YES }, &got)) word = CFBridgingRelease(got);
    }
    if (!word) { *why = @"Cannot unlock Chrome Safe Storage in Keychain"; return nil; }
    NSMutableData *key = [NSMutableData dataWithLength:16];
    CCKeyDerivationPBKDF(kCCPBKDF2, word.bytes, word.length, (const uint8_t *)"saltysalt", 9, kCCPRFHmacAlgSHA1, 1003, key.mutableBytes, key.length);
    return key;
}
static NSData *chrome_plain(NSData *shut, NSData *key, NSString **why) {
    if (shut.length < 3 || memcmp(shut.bytes, "v10", 3)) { *why = @"Unsupported Chrome encryption version on macOS"; return nil; }
    NSData *plain = aes(kCCDecrypt, key, "                ", (const uint8_t *)shut.bytes + 3, shut.length - 3);
    if (!plain) *why = @"Cannot decrypt Chrome data with this credential-store key";
    return plain;
}

static NSString *same_site(int64_t v) { return v == 0 ? @"None" : v == 1 ? @"Lax" : v == 2 ? @"Strict" : nil; }

// Cookies kept apart for one site inside another, or for a container, stay where they are: they'd be everybody's here.
static NSArray *cookies_of(NSDictionary *from, NSData **key, int *skipped, NSString **why) {
    NSMutableArray *out = [NSMutableArray array];
    bool fox = [from[@"firefox"] boolValue];
    NSString *at = from[@"path"], *path = [at stringByAppendingPathComponent:fox ? @"cookies.sqlite" : @"Network/Cookies"];
    if (!fox && ![NSFileManager.defaultManager fileExistsAtPath:path]) path = [at stringByAppendingPathComponent:@"Cookies"];
    if (![NSFileManager.defaultManager fileExistsAtPath:path]) return out;
    sqlite3 *db = database(path);
    sqlite3_stmt *q = NULL;
    if (!db) { *why = @"Cannot open the selected browser's cookie database"; return nil; }
    if (fox) {
        if (sqlite3_prepare_v2(db, "SELECT name, value, host, path, expiry, isSecure, isHttpOnly, sameSite, originAttributes FROM moz_cookies", -1, &q, NULL)) *why = @"Unsupported Firefox cookie database";
    } else {
        sqlite3_exec(db, "BEGIN", NULL, NULL, NULL);
        int64_t version = 0;
        if (!sqlite3_prepare_v2(db, "SELECT CAST(value AS INTEGER) FROM meta WHERE key='version'", -1, &q, NULL) && sqlite3_step(q) == SQLITE_ROW) version = sqlite3_column_int64(q, 0);
        sqlite3_finalize(q);
        q = NULL;
        if (!version) *why = @"Cannot read Chrome's cookie database version";
        else if (version != 24) *why = [NSString stringWithFormat:@"Unsupported Chrome cookie database version %lld", version];
        else if (sqlite3_prepare_v2(db, "SELECT name, value, host_key, path, expires_utc, is_secure, is_httponly, samesite, encrypted_value, top_frame_site_key, has_expires FROM cookies", -1, &q, NULL)) *why = @"Unsupported Chrome cookie database";
    }
    int step = SQLITE_DONE;
    while (!*why && (step = sqlite3_step(q)) == SQLITE_ROW) {
        if (text_at(q, fox ? 8 : 9).length) { ++*skipped; continue; }
        NSMutableDictionary *c = [@{ @"name": text_at(q, 0), @"value": text_at(q, 1), @"domain": text_at(q, 2), @"path": text_at(q, 3), @"secure": @(sqlite3_column_int(q, 5) != 0), @"http_only": @(sqlite3_column_int(q, 6) != 0) } mutableCopy];
        c[@"same_site"] = same_site(sqlite3_column_int64(q, 7));
        int64_t end = sqlite3_column_int64(q, 4);
        // (Firefox's newer files count it in thousandths)
        if (fox) c[@"expires"] = @(end > 100000000000 ? end / 1000 : end); else if (sqlite3_column_int(q, 10)) c[@"expires"] = @(end / 1000000 - 11644473600);
        NSData *shut = fox ? nil : blob_at(q, 8);
        if (shut.length) {
            if (!*key && !(*key = chrome_key(from[@"browser"], why))) break;
            NSData *plain = chrome_plain(shut, *key, why);
            if (!plain) break;
            // (its site's own mark before it: a value put by another's name isn't taken)
            uint8_t mark[CC_SHA256_DIGEST_LENGTH];
            NSData *domain = [c[@"domain"] dataUsingEncoding:NSUTF8StringEncoding];
            CC_SHA256(domain.bytes, (CC_LONG)domain.length, mark);
            if (plain.length < sizeof mark) { *why = @"Invalid encrypted Chrome cookie"; break; }
            if (memcmp(plain.bytes, mark, sizeof mark)) { *why = @"Chrome cookie belongs to a different domain"; break; }
            NSString *value = [[NSString alloc] initWithData:[plain subdataWithRange:NSMakeRange(sizeof mark, plain.length - sizeof mark)] encoding:NSUTF8StringEncoding];
            if (!value) { *why = @"Invalid Chrome cookie text"; break; }
            c[@"value"] = value;
        }
        [out addObject:c];
    }
    if (!*why && step != SQLITE_DONE) *why = fox ? @"Cannot read a Firefox cookie" : @"Cannot read a Chrome cookie";
    sqlite3_finalize(q);
    sqlite3_close(db);
    return *why ? nil : out;
}

static Vault *chrome_passwords(NSDictionary *from, NSData **key, NSString **why) {
    Vault *v = [NSMutableDictionary dictionary];
    NSString *path = [from[@"path"] stringByAppendingPathComponent:@"Login Data"];
    if (![NSFileManager.defaultManager fileExistsAtPath:path]) return v;
    sqlite3 *db = database(path);
    if (!db) { *why = @"Cannot open the browser's saved passwords. Close the browser and retry."; return nil; }
    sqlite3_stmt *q = NULL;
    int step = SQLITE_DONE;
    if (sqlite3_prepare_v2(db, "SELECT origin_url, username_value, password_value FROM logins WHERE blacklisted_by_user = 0", -1, &q, NULL)) *why = @"Unsupported browser password database";
    while (!*why && (step = sqlite3_step(q)) == SQLITE_ROW) {
        NSString *site = origin_of(text_at(q, 0));
        NSData *shut = blob_at(q, 2);
        if (!site || !shut.length) continue;
        if (!*key && !(*key = chrome_key(from[@"browser"], why))) break;
        NSData *plain = chrome_plain(shut, *key, why);
        NSString *word = plain ? [[NSString alloc] initWithData:plain encoding:NSUTF8StringEncoding] : nil;
        if (!word) { if (!*why) *why = @"Invalid saved password text"; break; }
        put(v, site, text_at(q, 1), word);
    }
    if (!*why && step != SQLITE_DONE) *why = @"Cannot read a saved password";
    sqlite3_finalize(q);
    sqlite3_close(db);
    return *why ? nil : v;
}

// By Firefox's own library, which opens its keys to read. One locked with a password of the person's says so, and is left.
typedef struct { int kind; unsigned char *data; unsigned int len; } Item;
static Vault *firefox_passwords(NSDictionary *from, NSString **why) {
    Vault *v = [NSMutableDictionary dictionary];
    NSString *path = [from[@"path"] stringByAppendingPathComponent:@"logins.json"];
    if (![NSFileManager.defaultManager fileExistsAtPath:path]) return v;
    NSData *file = [NSData dataWithContentsOfFile:path];
    if (!file) { *why = @"Cannot read Firefox logins"; return nil; }
    id all = [NSJSONSerialization JSONObjectWithData:file options:0 error:nil];
    NSArray *rows = [all isKindOfClass:NSDictionary.class] ? all[@"logins"] : nil;
    if (![rows isKindOfClass:NSArray.class]) { *why = @"Invalid Firefox logins file"; return nil; }
    if (!rows.count) return v;
    dlopen("/Applications/Firefox.app/Contents/MacOS/libmozglue.dylib", RTLD_NOW | RTLD_GLOBAL);
    void *lib = NULL;
    for (NSString *p in @[@"/Applications/Firefox.app/Contents/MacOS/libnss3.dylib", @"/opt/homebrew/lib/libnss3.dylib", @"/usr/local/lib/libnss3.dylib"]) if (!lib) lib = dlopen(p.UTF8String, RTLD_NOW);
    if (!lib) { *why = @"Firefox password import needs Firefox's NSS library. Install Firefox or use a password CSV export."; return nil; }
    int (*init)(const char *) = dlsym(lib, "NSS_Init"), (*active)(void) = dlsym(lib, "NSS_IsInitialized"), (*over)(void) = dlsym(lib, "NSS_Shutdown"), (*opened)(Item *, Item *, void *) = dlsym(lib, "PK11SDR_Decrypt");
    void (*let)(Item *, int) = dlsym(lib, "SECITEM_ZfreeItem");
    if (!init || !active || !over || !opened || !let) { *why = @"NSS decryption is unavailable"; return nil; }
    if (active() || init([@"sql:" stringByAppendingString:from[@"path"]].UTF8String)) { *why = @"Cannot unlock the Firefox password database. Close Firefox and retry."; return nil; }
    NSString *(^plain)(id) = ^NSString *(id shut) {
        NSMutableData *b = [shut isKindOfClass:NSString.class] ? [[NSMutableData alloc] initWithBase64EncodedString:shut options:0] : nil;
        Item in = { 0, b.mutableBytes, (unsigned)b.length }, out = { 0, NULL, 0 };
        if (!b || opened(&in, &out, NULL)) return nil;
        NSString *s = [[NSString alloc] initWithBytes:out.data ?: (unsigned char *)"" length:out.len encoding:NSUTF8StringEncoding];
        let(&out, 0);
        return s;
    };
    for (NSDictionary *r in rows) {
        if (![r isKindOfClass:NSDictionary.class] || ![r[@"hostname"] isKindOfClass:NSString.class]) continue;
        NSString *site = origin_of(r[@"hostname"]);
        if (!site) continue;
        NSString *user = plain(r[@"encryptedUsername"]), *word = plain(r[@"encryptedPassword"]);
        if (!user || !word) { *why = @"Firefox passwords are locked. Use a password CSV export for a profile protected by a Primary Password."; break; }
        put(v, site, user, word);
    }
    over();
    return *why ? nil : v;
}

static void bring_in(uint32_t window, NSString *key, NSDictionary *d, WKHTTPCookieStore *to) {
    NSData *lock = nil;
    NSString *why = nil;
    int skipped = 0;
    NSArray *cookies = cookies_of(d, &lock, &skipped, &why);
    // (their passwords aren't opened at all unless they're asked for)
    Vault *words = cookies && [d[@"passwords"] boolValue] ? [d[@"firefox"] boolValue] ? firefox_passwords(d, &why) : chrome_passwords(d, &lock, &why) : nil;
    if (why) return refuse(window, key, why);
    on_main(^{
        __block int n = 0;
        n = cookies_put(to, cookies, ^{
            dispatch_async(line(), ^{
                NSString *bad = nil;
                NSInteger saved = words ? vault_add(d[@"profile"], words, &bad) : -1;
                answer(window, key, @{ @"cookies": @(n), @"skipped": @(skipped), @"passwords": @(saved), @"why": bad ?: @"" });
            });
        });
    });
}

// ---- What's asked: `page` is the one to fill in, `to` the profile's cookies.

static NSString *const FILL =
    @"if (window !== window.top || location.origin !== site) return false;\n"
    "const visible = e => !e.disabled && !e.readOnly && e.getClientRects().length > 0;\n"
    "const fields = [...document.querySelectorAll('input[type=password]')].filter(visible);\n"
    "if (fields.length !== 1 || fields[0].autocomplete === 'new-password') return false;\n"
    "const field = fields[0];\n"
    "if (field.form && new URL(field.form.action, location.href).origin !== site) return false;\n"
    "const login = [...(field.form || document).querySelectorAll('input')].find(e => visible(e) && ['email','text','tel'].includes(e.type) && e.autocomplete !== 'one-time-code');\n"
    "const fill = (e, value) => {\n"
    "    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, value);\n"
    "    e.dispatchEvent(new Event('input', {bubbles:true}));\n"
    "    e.dispatchEvent(new Event('change', {bubbles:true}));\n"
    "};\n"
    "if (login && user) fill(login, user);\n"
    "if (location.origin !== site || !field.isConnected) return false;\n"
    "fill(field, password);\n"
    "return true;";

bool sign_ins(uint32_t window, NSString *key, NSDictionary *d, WKWebView *page, WKContentWorld *world, WKHTTPCookieStore *to) {
    NSString *what = d[@"do"];
    if ([what isEqual:@"browsers"]) { dispatch_async(line(), ^{ browsers(window, key); }); return true; }
    if ([what isEqual:@"import"]) { dispatch_async(line(), ^{ bring_in(window, key, d, to); }); return true; }
    if ([what isEqual:@"csv"]) { dispatch_async(line(), ^{ from_csv(window, key, d); }); return true; }
    bool fill = [what isEqual:@"fill"];
    if (!fill && ![what isEqual:@"passwords"]) return false;
    NSString *site = origin_of(page.URL.absoluteString);
    if (!site) { refuse(window, key, @"Open an HTTPS login page first"); return true; }
    if (fill && ![site isEqual:d[@"site"]]) { answer(window, key, @{ @"filled": @NO }); return true; }
    dispatch_async(line(), ^{
        NSString *why = nil;
        Vault *v = vault_open(d[@"profile"], false, NULL, &why);
        NSDictionary *mine = v[site];
        if (!v || !mine.count) return refuse(window, key, why ?: @"No password saved for this site");
        if (!fill) return answer(window, key, @{ @"site": site, @"users": [mine.allKeys sortedArrayUsingSelector:@selector(compare:)] });
        NSString *user = d[@"user"] ?: @"", *word = mine[user];
        if (!word) return refuse(window, key, @"No password saved for this site");
        on_main(^{
            [page callAsyncJavaScript:FILL arguments:@{ @"site": site, @"user": user, @"password": word } inFrame:nil inContentWorld:world completionHandler:^(id x, NSError *e) { (void)e; answer(window, key, @{ @"filled": @([x isEqual:@YES]) }); }];
        });
    });
    return true;
}
