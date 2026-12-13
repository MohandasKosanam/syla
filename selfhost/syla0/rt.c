/* SYLA/0 bootstrap runtime — implementation. See rt.h for the contract. */
#include "rt.h"

#include <float.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

/* ---------- allocation ---------- */

static unsigned long long g_syla_alloc_limit = 0ULL;
static int g_syla_alloc_init = 0;

/* Live tracked bytes: every syla_alloc adds its size, every tracked free
 * subtracts it. The SYLA_MAX_ALLOC_BYTES ceiling therefore bounds the live
 * working set, not the cumulative allocation history, so a bounded
 * long-running program keeps running even though its total history is
 * unbounded. `syla_alloc_bytes()` reports live bytes. */
static unsigned long long g_syla_live_bytes = 0ULL;
static unsigned long long g_syla_peak_live = 0ULL;

static void *syla_bad_alloc(void) {
    fputs("syla: out of memory\n", stderr);
    exit(70);
    return NULL;
}

static void syla_track(long long n) {
    size_t sz = (size_t)(n > 0 ? n : 1);
    if (g_syla_live_bytes > ~0ULL - (unsigned long long)sz) syla_bad_alloc();
    g_syla_live_bytes += (unsigned long long)sz;
    if (g_syla_live_bytes > g_syla_peak_live) g_syla_peak_live = g_syla_live_bytes;
}

static void syla_untrack(long long n) {
    size_t sz = (size_t)(n > 0 ? n : 1);
    if ((unsigned long long)sz <= g_syla_live_bytes)
        g_syla_live_bytes -= (unsigned long long)sz;
}

long long syla_alloc_bytes(void) {
    return (long long)g_syla_live_bytes;
}

long long syla_peak_alloc_bytes(void) {
    return (long long)g_syla_peak_live;
}

void *syla_alloc(long long n) {
    if (n < 0) {
        fputs("syla: invalid negative allocation size\n", stderr);
        exit(70);
    }
    if (!g_syla_alloc_init) {
        g_syla_alloc_init = 1;
        const char *lim = getenv("SYLA_MAX_ALLOC_BYTES");
        if (lim && lim[0]) {
            long long parsed = strtoll(lim, NULL, 10);
            if (parsed > 0) g_syla_alloc_limit = (unsigned long long)parsed;
        }
    }
    size_t sz = (size_t)(n > 0 ? n : 1);
    if (g_syla_alloc_limit > 0ULL &&
        (sz > g_syla_alloc_limit ||
         g_syla_live_bytes > g_syla_alloc_limit - (unsigned long long)sz)) {
        fputs("syla: allocation limit SYLA_MAX_ALLOC_BYTES exceeded\n", stderr);
        exit(70);
    }
    long long *hdr = (long long *)calloc(1, sz + sizeof(long long));
    if (hdr == NULL) syla_bad_alloc();
    *hdr = (long long)sz;
    syla_track(n);
    return (void *)(hdr + 1);
}

/* Tracked frees. `syla_tracked_free` frees a block from syla_alloc and
 * subtracts its size from the live count. Double frees of an already-freed
 * block are not detectable here (the header is gone), so callers must not
 * free twice; the runtime never does. */
static void syla_tracked_free(void *p) {
    if (p == NULL) return;
    long long *hdr = ((long long *)p) - 1;
    long long sz = *hdr;
    free(hdr);
    syla_untrack(sz);
}

/* ---------- internal temporary reclamation (P1-01) ---------- */

/* A LIFO registry of runtime-internal scratch buffers. Program values and
 * compiler arenas are never registered here, so they keep the documented
 * bootstrap-arena lifetime. Scratch buffers (file-read buffers, list/map
 * growth arrays, rehash buckets) are registered with syla_alloc_tmp and
 * released with syla_tmp_release, or all released at once with
 * syla_tmp_unwind on an error path. Releasing one buffer never touches any
 * other, because every buffer is individually owned and tracked. */
static void **g_tmp_stack = NULL;
static long long g_tmp_cap = 0;
static long long g_tmp_top = 0;

static void syla_tmp_push(void *p) {
    if (p == NULL) return;
    if (g_tmp_top >= g_tmp_cap) {
        long long ncap = g_tmp_cap == 0 ? 64 : g_tmp_cap * 2;
        void **np = (void **)realloc(g_tmp_stack, (size_t)ncap * sizeof(void *));
        if (np == NULL) syla_bad_alloc();
        g_tmp_stack = np;
        g_tmp_cap = ncap;
    }
    g_tmp_stack[g_tmp_top] = p;
    g_tmp_top = g_tmp_top + 1;
}

static void *syla_alloc_tmp(long long n) {
    void *p = syla_alloc(n);
    syla_tmp_push(p);
    return p;
}

static long long syla_tmp_mark(void) { return g_tmp_top; }

/* Free every temporary registered after `mark`. Error paths call this so a
 * failed read or parse cannot leak its scratch buffers. */
static void syla_tmp_unwind(long long mark) {
    while (g_tmp_top > mark) {
        g_tmp_top = g_tmp_top - 1;
        syla_tracked_free(g_tmp_stack[g_tmp_top]);
    }
}

/* Free one registered temporary and unregister it. A pointer that was never
 * registered is ignored, so a second release of the same buffer is a no-op
 * rather than a double free. */
static void syla_tmp_release(void *p) {
    if (p == NULL) return;
    for (long long i = g_tmp_top - 1; i >= 0; i--) {
        if (g_tmp_stack[i] == p) {
            for (long long j = i; j + 1 < g_tmp_top; j++) g_tmp_stack[j] = g_tmp_stack[j + 1];
            g_tmp_top = g_tmp_top - 1;
            syla_tracked_free(p);
            return;
        }
    }
}

/* Integer division follows SYLA semantics: truncation toward zero, and a zero
 * divisor traps instead of invoking undefined C behaviour. */
static void syla_div_zero(void) {
    fflush(stdout);
    fputs("runtime error: integer division by zero\n", stderr);
    exit(1);
}

long long syla_div(long long a, long long b) {
    if (b == 0) syla_div_zero();
    if (b == -1 && a == (long long)(-9223372036854775807LL - 1)) syla_div_zero();
    return a / b;
}

long long syla_mod(long long a, long long b) {
    if (b == 0) syla_div_zero();
    if (b == -1) return 0;
    return a % b;
}

static SylaStr *str_new(long long len) {
    SylaStr *s = (SylaStr *)syla_alloc((long long)sizeof(SylaStr));
    s->len = len;
    s->p = (char *)syla_alloc(len + 1);
    return s;
}

static SylaStr *str_from(const char *p, long long len) {
    SylaStr *s = str_new(len);
    if (len > 0) memcpy(s->p, p, (size_t)len);
    s->p[len] = '\0';
    return s;
}

/* ---------- text ---------- */

SylaStr *syla_str(const char *lit) {
    return str_from(lit, (long long)strlen(lit));
}

SylaStr *syla_cat(SylaStr *a, SylaStr *b) {
    SylaStr *s = str_new(a->len + b->len);
    if (a->len > 0) memcpy(s->p, a->p, (size_t)a->len);
    if (b->len > 0) memcpy(s->p + a->len, b->p, (size_t)b->len);
    s->p[s->len] = '\0';
    return s;
}

long long syla_len_str(SylaStr *s) { return s->len; }

int syla_eq_str(SylaStr *a, SylaStr *b) {
    if (a->len != b->len) return 0;
    if (a->len == 0) return 1;
    return memcmp(a->p, b->p, (size_t)a->len) == 0;
}

SylaStr *syla_substr(SylaStr *s, long long start, long long end) {
    long long lo = start < 0 ? 0 : start;
    long long hi = end < 0 ? 0 : end;
    if (lo > s->len) lo = s->len;
    if (hi > s->len) hi = s->len;
    if (hi < lo) hi = lo;
    return str_from(s->p + lo, hi - lo);
}

SylaStr *syla_str_at(SylaStr *s, long long i) {
    if (i < 0 || i >= s->len) return syla_str("");
    return str_from(s->p + i, 1);
}

long long syla_index_of(SylaStr *s, SylaStr *sub) {
    if (sub->len == 0) return 0;
    if (sub->len > s->len) return -1;
    for (long long i = 0; i + sub->len <= s->len; i++) {
        if (memcmp(s->p + i, sub->p, (size_t)sub->len) == 0) return i;
    }
    return -1;
}

int syla_text_contains(SylaStr *s, SylaStr *sub) {
    return syla_index_of(s, sub) >= 0;
}

int syla_starts_with(SylaStr *s, SylaStr *p) {
    if (p->len > s->len) return 0;
    if (p->len == 0) return 1;
    return memcmp(s->p, p->p, (size_t)p->len) == 0;
}

int syla_ends_with(SylaStr *s, SylaStr *p) {
    if (p->len > s->len) return 0;
    if (p->len == 0) return 1;
    return memcmp(s->p + (s->len - p->len), p->p, (size_t)p->len) == 0;
}

SylaStrList *syla_strlist_new(void) {
    SylaStrList *l = (SylaStrList *)syla_alloc((long long)sizeof(SylaStrList));
    l->len = 0;
    l->cap = 0;
    l->p = NULL;
    return l;
}

void syla_strlist_push(SylaStrList *l, SylaStr *v) {
    if (l->len == l->cap) {
        long long ncap = l->cap == 0 ? 4 : l->cap * 2;
        SylaStr **np = (SylaStr **)syla_alloc((long long)sizeof(SylaStr *) * ncap);
        if (l->len > 0) memcpy(np, l->p, (size_t)sizeof(SylaStr *) * (size_t)l->len);
        syla_tracked_free(l->p);
        l->p = np;
        l->cap = ncap;
    }
    l->p[l->len] = v;
    l->len = l->len + 1;
}

void syla_strlist_shrink(SylaStrList *l) {
    if (l->len == 0) {
        syla_tracked_free(l->p);
        l->p = NULL;
        l->cap = 0;
        return;
    }
    if (l->cap > l->len * 2) {
        long long ncap = l->len;
        SylaStr **np = (SylaStr **)syla_alloc((long long)sizeof(SylaStr *) * ncap);
        memcpy(np, l->p, (size_t)sizeof(SylaStr *) * (size_t)l->len);
        syla_tracked_free(l->p);
        l->p = np;
        l->cap = ncap;
    }
}

void syla_strlist_clear(SylaStrList *l) {
    l->len = 0;
    syla_strlist_shrink(l);
}

SylaStr *syla_strlist_at(SylaStrList *l, long long i) {
    if (i < 0 || i >= l->len) return syla_str("");
    return l->p[i];
}

void syla_strlist_set(SylaStrList *l, long long i, SylaStr *v) {
    if (i < 0 || i >= l->len) return;
    l->p[i] = v;
}

int syla_strlist_contains(SylaStrList *l, SylaStr *v) {
    for (long long i = 0; i < l->len; i++) {
        if (syla_eq_str(l->p[i], v)) return 1;
    }
    return 0;
}

/* List.pop follows the stdlib contract: Some(value) for a non-empty list,
 * None for an empty one. */
SylaChoice *syla_strlist_pop_opt(SylaStrList *l) {
    if (l->len == 0) return syla_new_choice(syla_str("None"), syla_ptrlist_new());
    l->len = l->len - 1;
    return syla_new_choice(syla_str("Some"), syla_ptrlist_of(1, l->p[l->len]));
}

long long syla_strlist_len(SylaStrList *l) { return l->len; }

SylaStrList *syla_strlist_of(long long n, ...) {
    SylaStrList *l = syla_strlist_new();
    va_list ap;
    va_start(ap, n);
    for (long long i = 0; i < n; i++) syla_strlist_push(l, va_arg(ap, SylaStr *));
    va_end(ap);
    return l;
}

SylaStrList *syla_split(SylaStr *s, SylaStr *sep) {
    SylaStrList *out = syla_strlist_new();
    if (sep->len == 0) {
        syla_strlist_push(out, str_from(s->p, s->len));
        return out;
    }
    long long start = 0;
    long long i = 0;
    while (i + sep->len <= s->len) {
        if (memcmp(s->p + i, sep->p, (size_t)sep->len) == 0) {
            syla_strlist_push(out, str_from(s->p + start, i - start));
            i = i + sep->len;
            start = i;
        } else {
            i = i + 1;
        }
    }
    syla_strlist_push(out, str_from(s->p + start, s->len - start));
    return out;
}

SylaStr *syla_join(SylaStrList *items, SylaStr *sep) {
    long long total = 0;
    for (long long i = 0; i < items->len; i++) {
        total = total + items->p[i]->len;
        if (i + 1 < items->len) total = total + sep->len;
    }
    SylaStr *s = str_new(total);
    long long at = 0;
    for (long long i = 0; i < items->len; i++) {
        SylaStr *it = items->p[i];
        if (it->len > 0) {
            memcpy(s->p + at, it->p, (size_t)it->len);
            at = at + it->len;
        }
        if (i + 1 < items->len && sep->len > 0) {
            memcpy(s->p + at, sep->p, (size_t)sep->len);
            at = at + sep->len;
        }
    }
    s->p[s->len] = '\0';
    return s;
}

static int is_space(char c) {
    return c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\v' || c == '\f';
}

SylaStr *syla_trim(SylaStr *s) {
    long long lo = 0;
    long long hi = s->len;
    while (lo < hi && is_space(s->p[lo])) lo++;
    while (hi > lo && is_space(s->p[hi - 1])) hi--;
    return str_from(s->p + lo, hi - lo);
}

SylaStr *syla_lower(SylaStr *s) {
    SylaStr *o = str_new(s->len);
    for (long long i = 0; i < s->len; i++) {
        char c = s->p[i];
        if (c >= 'A' && c <= 'Z') c = (char)(c - 'A' + 'a');
        o->p[i] = c;
    }
    return o;
}

SylaStr *syla_upper(SylaStr *s) {
    SylaStr *o = str_new(s->len);
    for (long long i = 0; i < s->len; i++) {
        char c = s->p[i];
        if (c >= 'a' && c <= 'z') c = (char)(c - 'a' + 'A');
        o->p[i] = c;
    }
    return o;
}

SylaStr *syla_replace(SylaStr *s, SylaStr *from, SylaStr *to) {
    if (from->len == 0) return s;
    SylaStrList *parts = syla_strlist_new();
    long long start = 0;
    long long i = 0;
    while (i + from->len <= s->len) {
        if (memcmp(s->p + i, from->p, (size_t)from->len) == 0) {
            syla_strlist_push(parts, str_from(s->p + start, i - start));
            i = i + from->len;
            start = i;
        } else {
            i = i + 1;
        }
    }
    syla_strlist_push(parts, str_from(s->p + start, s->len - start));
    return syla_join(parts, to);
}

SylaStr *syla_repeat(SylaStr *s, long long n) {
    if (n <= 0 || s->len == 0) return syla_str("");
    SylaStr *o = str_new(s->len * n);
    for (long long k = 0; k < n; k++) {
        memcpy(o->p + (k * s->len), s->p, (size_t)s->len);
    }
    o->p[o->len] = '\0';
    return o;
}

SylaStr *syla_from_int(long long v) {
    char buf[32];
    int n = snprintf(buf, sizeof(buf), "%lld", v);
    return str_from(buf, (long long)n);
}

SylaStr *syla_from_bool(int v) { return syla_str(v ? "true" : "false"); }

/* text::chars — one code point per element, decoded as UTF-8. Invalid bytes are
 * preserved as single elements so the caller can still scan the source. */
SylaIntList *syla_text_chars(SylaStr *s) {
    SylaIntList *l = syla_intlist_new();
    long long i = 0;
    while (i < s->len) {
        unsigned char c = (unsigned char)s->p[i];
        unsigned int cp = c;
        int n = 1;
        if ((c & 0xE0) == 0xC0) {
            cp = c & 0x1F;
            n = 2;
        } else if ((c & 0xF0) == 0xE0) {
            cp = c & 0x0F;
            n = 3;
        } else if ((c & 0xF8) == 0xF0) {
            cp = c & 0x07;
            n = 4;
        }
        for (int k = 1; k < n; k++) {
            if (i + k < s->len) cp = (cp << 6) | ((unsigned char)s->p[i + k] & 0x3F);
        }
        syla_intlist_push(l, (long long)cp);
        i += n;
    }
    return l;
}

/* Shortest round-trip decimal text for a double, matching the Stage 0 display
 * rules (`Value::display_str`): a finite integral value gets one fractional
 * digit ("3.0"); every other value uses the shortest digit string that reads
 * back as the same double. Plain decimal notation, never an exponent. */
static void syla_fmt_f64(double v, char *out, size_t cap) {
    char sci[64];
    char digits[32];
    char body[400];
    size_t i;
    size_t b = 0;
    int prec;
    int nd = 0;
    int e10 = 0;
    int neg = 0;
    int k;
    if (v != v) {
        snprintf(out, cap, "NaN");
        return;
    }
    if (!(v >= -DBL_MAX && v <= DBL_MAX)) {
        snprintf(out, cap, v > 0 ? "inf" : "-inf");
        return;
    }
    for (prec = 1; prec <= 17; prec++) {
        snprintf(sci, sizeof(sci), "%.*e", prec - 1, v);
        if (strtod(sci, NULL) == v) break;
    }
    i = 0;
    if (sci[i] == '-') {
        neg = 1;
        i++;
    }
    while (sci[i] != '\0' && sci[i] != 'e' && sci[i] != 'E') {
        if (sci[i] >= '0' && sci[i] <= '9' && nd < (int)sizeof(digits) - 1) digits[nd++] = sci[i];
        i++;
    }
    if (sci[i] != '\0') e10 = atoi(sci + i + 1);
    while (nd > 1 && digits[nd - 1] == '0') nd--;
    if (neg) body[b++] = '-';
    if (e10 >= 0) {
        int frac = nd - (e10 + 1);
        for (k = 0; k <= e10; k++) body[b++] = (k < nd ? digits[k] : '0');
        body[b++] = '.';
        if (frac <= 0) {
            body[b++] = '0';
        } else {
            for (k = e10 + 1; k < nd; k++) body[b++] = digits[k];
        }
    } else {
        body[b++] = '0';
        body[b++] = '.';
        for (k = 0; k < -e10 - 1; k++) body[b++] = '0';
        for (k = 0; k < nd; k++) body[b++] = digits[k];
    }
    body[b] = '\0';
    snprintf(out, cap, "%s", body);
}

SylaStr *syla_from_f64(double v) {
    char buf[512];
    syla_fmt_f64(v, buf, sizeof(buf));
    return str_from(buf, (long long)strlen(buf));
}

/* UTF-8 encoding of one code point; returns the byte count. */
static int syla_utf8_encode(unsigned int cp, char *buf) {
    int n = 0;
    if (cp <= 0x7F) {
        buf[n++] = (char)cp;
    } else if (cp <= 0x7FF) {
        buf[n++] = (char)(0xC0 | (cp >> 6));
        buf[n++] = (char)(0x80 | (cp & 0x3F));
    } else if (cp <= 0xFFFF) {
        buf[n++] = (char)(0xE0 | (cp >> 12));
        buf[n++] = (char)(0x80 | ((cp >> 6) & 0x3F));
        buf[n++] = (char)(0x80 | (cp & 0x3F));
    } else {
        buf[n++] = (char)(0xF0 | (cp >> 18));
        buf[n++] = (char)(0x80 | ((cp >> 12) & 0x3F));
        buf[n++] = (char)(0x80 | ((cp >> 6) & 0x3F));
        buf[n++] = (char)(0x80 | (cp & 0x3F));
    }
    buf[n] = '\0';
    return n;
}

SylaStr *syla_from_char(int v) {
    char buf[8];
    int n = syla_utf8_encode((unsigned int)v, buf);
    return str_from(buf, (long long)n);
}

SylaStr *syla_from_bytes(SylaBytes *b) {
    char buf[48];
    int n = snprintf(buf, sizeof(buf), "<Bytes %lld>", b == NULL ? 0 : b->len);
    return str_from(buf, (long long)n);
}

/* ---------- integer lists ---------- */

SylaIntList *syla_intlist_new(void) {
    SylaIntList *l = (SylaIntList *)syla_alloc((long long)sizeof(SylaIntList));
    l->len = 0;
    l->cap = 0;
    l->p = NULL;
    return l;
}

void syla_intlist_push(SylaIntList *l, long long v) {
    if (l->len == l->cap) {
        long long ncap = l->cap == 0 ? 4 : l->cap * 2;
        long long *np = (long long *)syla_alloc((long long)sizeof(long long) * ncap);
        if (l->len > 0) memcpy(np, l->p, (size_t)sizeof(long long) * (size_t)l->len);
        syla_tracked_free(l->p);
        l->p = np;
        l->cap = ncap;
    }
    l->p[l->len] = v;
    l->len = l->len + 1;
}

void syla_intlist_shrink(SylaIntList *l) {
    if (l->len == 0) {
        syla_tracked_free(l->p);
        l->p = NULL;
        l->cap = 0;
        return;
    }
    if (l->cap > l->len * 2) {
        long long *np = (long long *)syla_alloc((long long)sizeof(long long) * l->len);
        memcpy(np, l->p, (size_t)sizeof(long long) * (size_t)l->len);
        syla_tracked_free(l->p);
        l->p = np;
        l->cap = l->len;
    }
}

void syla_intlist_clear(SylaIntList *l) {
    l->len = 0;
    syla_intlist_shrink(l);
}

long long syla_intlist_at(SylaIntList *l, long long i) {
    if (i < 0 || i >= l->len) return 0;
    return l->p[i];
}

void syla_intlist_set(SylaIntList *l, long long i, long long v) {
    if (i < 0 || i >= l->len) return;
    l->p[i] = v;
}

long long syla_intlist_len(SylaIntList *l) { return l->len; }

SylaIntList *syla_intlist_of(long long n, ...) {
    SylaIntList *l = syla_intlist_new();
    va_list ap;
    va_start(ap, n);
    for (long long i = 0; i < n; i++) syla_intlist_push(l, va_arg(ap, long long));
    va_end(ap);
    return l;
}

int syla_intlist_contains(SylaIntList *l, long long v) {
    for (long long i = 0; i < l->len; i++) {
        if (l->p[i] == v) return 1;
    }
    return 0;
}

SylaChoice *syla_intlist_pop_opt(SylaIntList *l) {
    if (l->len == 0) return syla_new_choice(syla_str("None"), syla_ptrlist_new());
    l->len = l->len - 1;
    return syla_new_choice(syla_str("Some"), syla_ptrlist_of(1, syla_box_int(l->p[l->len])));
}

/* ---------- pointer lists (records) ---------- */

SylaPtrList *syla_ptrlist_new(void) {
    SylaPtrList *l = (SylaPtrList *)syla_alloc((long long)sizeof(SylaPtrList));
    l->len = 0;
    l->cap = 0;
    l->p = NULL;
    return l;
}

void syla_ptrlist_push(SylaPtrList *l, void *v) {
    if (l->len == l->cap) {
        long long ncap = l->cap == 0 ? 4 : l->cap * 2;
        void **np = (void **)syla_alloc((long long)sizeof(void *) * ncap);
        if (l->len > 0) memcpy(np, l->p, (size_t)sizeof(void *) * (size_t)l->len);
        syla_tracked_free(l->p);
        l->p = np;
        l->cap = ncap;
    }
    l->p[l->len] = v;
    l->len = l->len + 1;
}

void syla_ptrlist_shrink(SylaPtrList *l) {
    if (l->len == 0) {
        syla_tracked_free(l->p);
        l->p = NULL;
        l->cap = 0;
        return;
    }
    if (l->cap > l->len * 2) {
        void **np = (void **)syla_alloc((long long)sizeof(void *) * l->len);
        memcpy(np, l->p, (size_t)sizeof(void *) * (size_t)l->len);
        syla_tracked_free(l->p);
        l->p = np;
        l->cap = l->len;
    }
}

void syla_ptrlist_clear(SylaPtrList *l) {
    l->len = 0;
    syla_ptrlist_shrink(l);
}

void *syla_ptrlist_at(SylaPtrList *l, long long i) {
    if (i < 0 || i >= l->len) return NULL;
    return l->p[i];
}

void syla_ptrlist_set(SylaPtrList *l, long long i, void *v) {
    if (i < 0 || i >= l->len) return;
    l->p[i] = v;
}

long long syla_ptrlist_len(SylaPtrList *l) { return l->len; }

SylaChoice *syla_ptrlist_pop_opt(SylaPtrList *l) {
    if (l->len == 0) return syla_new_choice(syla_str("None"), syla_ptrlist_new());
    l->len = l->len - 1;
    return syla_new_choice(syla_str("Some"), syla_ptrlist_of(1, l->p[l->len]));
}

SylaPtrList *syla_ptrlist_of(long long n, ...) {
    SylaPtrList *l = syla_ptrlist_new();
    va_list ap;
    va_start(ap, n);
    for (long long i = 0; i < n; i++) syla_ptrlist_push(l, va_arg(ap, void *));
    va_end(ap);
    return l;
}

/* ---------- host boundary ---------- */

static SylaStrList *g_args = NULL;

void syla_init_args(int argc, char **argv) {
#ifdef _WIN32
    /* Keep generated programs byte-identical to the VM and to each other:
     * no CRLF translation on stdout/stderr. */
    _setmode(_fileno(stdout), _O_BINARY);
    _setmode(_fileno(stderr), _O_BINARY);
#endif
    g_args = syla_strlist_new();
    for (int i = 1; i < argc; i++) {
        syla_strlist_push(g_args, syla_str(argv[i]));
    }
}

SylaStrList *syla_args(void) {
    if (g_args == NULL) g_args = syla_strlist_new();
    return g_args;
}

static SylaStr *read_all(FILE *f) {
    long long mark = syla_tmp_mark();
    long long cap = 4096;
    long long len = 0;
    char *buf = (char *)syla_alloc_tmp(cap);
    for (;;) {
        if (len + 4096 > cap) {
            long long ncap = cap * 2;
            char *nb = (char *)syla_alloc_tmp(ncap);
            if (len > 0) memcpy(nb, buf, (size_t)len);
            buf = nb;
            cap = ncap;
        }
        size_t got = fread(buf + len, 1, 4096, f);
        if (got == 0) break;
        len = len + (long long)got;
    }
    SylaStr *s = str_new(len);
    if (len > 0) memcpy(s->p, buf, (size_t)len);
    s->p[len] = '\0';
    syla_tmp_unwind(mark);
    return s;
}

SylaChoice *syla_read_file(SylaStr *path) {
    FILE *f = fopen(path->p, "rb");
    if (f == NULL) {
        SylaPtrList *pl = syla_ptrlist_of(1, syla_str(""));
        return syla_new_choice(syla_str("Err"), pl);
    }
    SylaStr *content = read_all(f);
    fclose(f);
    SylaPtrList *pl = syla_ptrlist_of(1, content);
    return syla_new_choice(syla_str("Ok"), pl);
}

SylaChoice *syla_write_file(SylaStr *path, SylaStr *content) {
    FILE *f = fopen(path->p, "wb");
    if (f == NULL) {
        SylaPtrList *pl = syla_ptrlist_of(1, syla_str("cannot open file for writing"));
        return syla_new_choice(syla_str("Err"), pl);
    }
    if (content->len > 0) fwrite(content->p, 1, (size_t)content->len, f);
    fclose(f);
    SylaPtrList *pl = syla_ptrlist_of(1, content);
    return syla_new_choice(syla_str("Ok"), pl);
}

int syla_file_exists(SylaStr *path) {
    FILE *f = fopen(path->p, "rb");
    if (f == NULL) return 0;
    fclose(f);
    return 1;
}

SylaChoice *syla_parse_int(SylaStr *s) {
    SylaStr *t = syla_trim(s);
    long long i = 0;
    int neg = 0;
    if (i < t->len && (t->p[i] == '-' || t->p[i] == '+')) {
        neg = t->p[i] == '-';
        i++;
    }
    if (i >= t->len) {
        SylaPtrList *pl = syla_ptrlist_of(1, syla_str("empty integer literal"));
        return syla_new_choice(syla_str("Err"), pl);
    }
    unsigned long long acc = 0;
    for (; i < t->len; i++) {
        char c = t->p[i];
        if (c < '0' || c > '9') {
            SylaPtrList *pl = syla_ptrlist_of(1, syla_str("invalid integer literal"));
            return syla_new_choice(syla_str("Err"), pl);
        }
        acc = acc * 10ULL + (unsigned long long)(c - '0');
    }
    SylaPtrList *pl = syla_ptrlist_of(1, syla_box_int(neg ? -(long long)acc : (long long)acc));
    return syla_new_choice(syla_str("Ok"), pl);
}

SylaChoice *syla_index_of_opt(SylaStr *s, SylaStr *sub) {
    long long i = syla_index_of(s, sub);
    if (i >= 0) {
        SylaPtrList *pl = syla_ptrlist_of(1, syla_box_int(i));
        return syla_new_choice(syla_str("Some"), pl);
    }
    return syla_new_choice(syla_str("None"), syla_ptrlist_new());
}

SylaStr *syla_resstr_unwrap_or(SylaChoice *r, SylaStr *dflt) {
    if (syla_is_choice(r, syla_str("Ok"))) {
        return (SylaStr *)syla_choice_field(r, 0);
    }
    return dflt;
}

long long syla_resint_unwrap_or(SylaChoice *r, long long dflt) {
    if (syla_is_choice(r, syla_str("Ok"))) {
        return *(long long *)syla_choice_field(r, 0);
    }
    return dflt;
}

double syla_resf64_unwrap_or(SylaChoice *r, double dflt) {
    if (syla_is_choice(r, syla_str("Ok"))) {
        return *(double *)syla_choice_field(r, 0);
    }
    return dflt;
}

void *syla_resptr_unwrap_or(SylaChoice *r, void *dflt) {
    if (syla_is_choice(r, syla_str("Ok"))) {
        return syla_choice_field(r, 0);
    }
    return dflt;
}

long long syla_optint_unwrap_or(SylaChoice *o, long long dflt) {
    if (syla_is_choice(o, syla_str("Some"))) {
        return *(long long *)syla_choice_field(o, 0);
    }
    return dflt;
}

SylaStr *syla_optstr_unwrap_or(SylaChoice *o, SylaStr *dflt) {
    if (syla_is_choice(o, syla_str("Some"))) {
        return (SylaStr *)syla_choice_field(o, 0);
    }
    return dflt;
}

double syla_optf64_unwrap_or(SylaChoice *o, double dflt) {
    if (syla_is_choice(o, syla_str("Some"))) {
        return *(double *)syla_choice_field(o, 0);
    }
    return dflt;
}

void *syla_optptr_unwrap_or(SylaChoice *o, void *dflt) {
    if (syla_is_choice(o, syla_str("Some"))) {
        return syla_choice_field(o, 0);
    }
    return dflt;
}

/* ---------- bytes ---------- */

static SylaBytes *bytes_new(long long len) {
    SylaBytes *b = (SylaBytes *)syla_alloc((long long)sizeof(SylaBytes));
    b->len = len < 0 ? 0 : len;
    b->cap = b->len == 0 ? 4 : b->len;
    b->data = (unsigned char *)syla_alloc(b->cap);
    return b;
}

SylaBytes *syla_bytes_empty(void) { return bytes_new(0); }

SylaBytes *syla_bytes_from_text(SylaStr *s) {
    SylaBytes *b = bytes_new(s->len);
    if (s->len > 0) memcpy(b->data, s->p, (size_t)s->len);
    b->len = s->len;
    return b;
}

long long syla_bytes_len(SylaBytes *b) { return b == NULL ? 0 : b->len; }

SylaStr *syla_bytes_hex(SylaBytes *b) {
    static const char hexd[] = "0123456789abcdef";
    long long n = b->len;
    SylaStr *s = str_new(n * 2);
    for (long long i = 0; i < n; i++) {
        unsigned char v = b->data[i];
        s->p[i * 2] = hexd[v >> 4];
        s->p[i * 2 + 1] = hexd[v & 0x0F];
    }
    s->p[s->len] = '\0';
    return s;
}

static int hex_val(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

SylaChoice *syla_bytes_from_hex(SylaStr *hex) {
    SylaStr *t = syla_trim(hex);
    long long n = t->len;
    if (n % 2 != 0) {
        SylaPtrList *pl = syla_ptrlist_of(1, syla_str("odd hex length"));
        return syla_new_choice(syla_str("Err"), pl);
    }
    SylaBytes *b = bytes_new(n / 2);
    b->len = n / 2;
    for (long long i = 0; i < b->len; i++) {
        int hi = hex_val(t->p[i * 2]);
        int lo = hex_val(t->p[i * 2 + 1]);
        if (hi < 0 || lo < 0) {
            SylaPtrList *pl = syla_ptrlist_of(1, syla_str("invalid hex"));
            return syla_new_choice(syla_str("Err"), pl);
        }
        b->data[i] = (unsigned char)((hi << 4) | lo);
    }
    SylaPtrList *pl = syla_ptrlist_of(1, b);
    return syla_new_choice(syla_str("Ok"), pl);
}

SylaIntList *syla_bytes_to_list(SylaBytes *b) {
    SylaIntList *l = syla_intlist_new();
    for (long long i = 0; i < b->len; i++) syla_intlist_push(l, (long long)b->data[i]);
    return l;
}

SylaChoice *syla_bytes_from_list(SylaIntList *vals) {
    SylaBytes *b = bytes_new(vals->len);
    b->len = vals->len;
    for (long long i = 0; i < vals->len; i++) {
        long long v = vals->p[i];
        if (v < 0 || v > 255) {
            char msg[64];
            snprintf(msg, sizeof(msg), "byte out of range: %lld", v);
            SylaPtrList *pl = syla_ptrlist_of(1, syla_str(msg));
            return syla_new_choice(syla_str("Err"), pl);
        }
        b->data[i] = (unsigned char)v;
    }
    SylaPtrList *pl = syla_ptrlist_of(1, b);
    return syla_new_choice(syla_str("Ok"), pl);
}

SylaBytes *syla_bytes_concat(SylaBytes *a, SylaBytes *b) {
    SylaBytes *o = bytes_new(a->len + b->len);
    o->len = a->len + b->len;
    if (a->len > 0) memcpy(o->data, a->data, (size_t)a->len);
    if (b->len > 0) memcpy(o->data + a->len, b->data, (size_t)b->len);
    return o;
}

SylaChoice *syla_bytes_slice(SylaBytes *b, long long start, long long end) {
    long long lo = start < 0 ? 0 : start;
    long long hi = end < 0 ? 0 : end;
    if (lo > b->len) lo = b->len;
    if (hi > b->len) hi = b->len;
    if (hi < lo) hi = lo;
    SylaBytes *o = bytes_new(hi - lo);
    o->len = hi - lo;
    if (o->len > 0) memcpy(o->data, b->data + lo, (size_t)o->len);
    SylaPtrList *pl = syla_ptrlist_of(1, o);
    return syla_new_choice(syla_str("Ok"), pl);
}

/* UTF-8 validation that reports the same information as Rust's Utf8Error:
 * *up is the byte index of the first invalid byte, and *elen is the length of
 * the invalid sequence, or -1 when the input ends inside a sequence. */
static int utf8_scan(const unsigned char *d, long long n, long long *up, long long *elen) {
    long long i = 0;
    while (i < n) {
        unsigned char c = d[i];
        if (c <= 0x7F) { i++; continue; }
        if (c >= 0xC2 && c <= 0xDF) {
            if (i + 1 >= n) { *up = i; *elen = -1; return 0; }
            if ((d[i + 1] & 0xC0) != 0x80) { *up = i; *elen = 1; return 0; }
            i += 2;
            continue;
        }
        if (c >= 0xE0 && c <= 0xEF) {
            if (i + 1 < n) {
                int ok1 = (c == 0xE0) ? (d[i + 1] >= 0xA0 && d[i + 1] <= 0xBF)
                         : (c == 0xED) ? (d[i + 1] >= 0x80 && d[i + 1] <= 0x9F)
                         : (d[i + 1] >= 0x80 && d[i + 1] <= 0xBF);
                if (!ok1) { *up = i; *elen = 1; return 0; }
            }
            if (i + 2 >= n) { *up = i; *elen = -1; return 0; }
            if ((d[i + 2] & 0xC0) != 0x80) { *up = i; *elen = 2; return 0; }
            i += 3;
            continue;
        }
        if (c >= 0xF0 && c <= 0xF4) {
            if (i + 1 < n) {
                int ok1 = (c == 0xF0) ? (d[i + 1] >= 0x90 && d[i + 1] <= 0xBF)
                         : (c == 0xF4) ? (d[i + 1] >= 0x80 && d[i + 1] <= 0x8F)
                         : (d[i + 1] >= 0x80 && d[i + 1] <= 0xBF);
                if (!ok1) { *up = i; *elen = 1; return 0; }
            }
            if (i + 2 >= n) { *up = i; *elen = -1; return 0; }
            if ((d[i + 2] & 0xC0) != 0x80) { *up = i; *elen = 2; return 0; }
            if (i + 3 >= n) { *up = i; *elen = -1; return 0; }
            if ((d[i + 3] & 0xC0) != 0x80) { *up = i; *elen = 3; return 0; }
            i += 4;
            continue;
        }
        *up = i;
        *elen = 1;
        return 0;
    }
    return 1;
}

SylaChoice *syla_bytes_to_text(SylaBytes *b) {
    long long up = 0;
    long long elen = 0;
    if (!utf8_scan(b->data, b->len, &up, &elen)) {
        char msg[96];
        if (elen < 0) {
            snprintf(msg, sizeof(msg), "invalid UTF-8: incomplete utf-8 byte sequence from index %lld", up);
        } else {
            snprintf(msg, sizeof(msg), "invalid UTF-8: invalid utf-8 sequence of %lld bytes from index %lld", elen, up);
        }
        SylaPtrList *pl = syla_ptrlist_of(1, syla_str(msg));
        return syla_new_choice(syla_str("Err"), pl);
    }
    SylaStr *s = str_from((const char *)b->data, b->len);
    SylaPtrList *pl = syla_ptrlist_of(1, s);
    return syla_new_choice(syla_str("Ok"), pl);
}

SylaChoice *syla_bytes_get_opt(SylaBytes *b, long long i) {
    if (i < 0 || i >= b->len) {
        return syla_new_choice(syla_str("None"), syla_ptrlist_new());
    }
    SylaPtrList *pl = syla_ptrlist_of(1, syla_box_int((long long)b->data[i]));
    return syla_new_choice(syla_str("Some"), pl);
}

SylaChoice *syla_read_bytes(SylaStr *path) {
    FILE *f = fopen(path->p, "rb");
    if (f == NULL) {
        SylaPtrList *pl = syla_ptrlist_of(1, syla_str("cannot open file"));
        return syla_new_choice(syla_str("Err"), pl);
    }
    // read all
    long long mark = syla_tmp_mark();
    long long cap = 4096, len = 0;
    unsigned char *buf = (unsigned char *)syla_alloc_tmp(cap);
    for (;;) {
        if (len + 4096 > cap) {
            long long ncap = cap * 2;
            unsigned char *nb = (unsigned char *)syla_alloc_tmp(ncap);
            if (len > 0) memcpy(nb, buf, (size_t)len);
            buf = nb; cap = ncap;
        }
        size_t got = fread(buf + len, 1, 4096, f);
        if (got == 0) break;
        len = len + (long long)got;
    }
    fclose(f);
    SylaBytes *b = bytes_new(len);
    b->len = len;
    if (len > 0) memcpy(b->data, buf, (size_t)len);
    syla_tmp_unwind(mark);
    SylaPtrList *pl = syla_ptrlist_of(1, b);
    return syla_new_choice(syla_str("Ok"), pl);
}

SylaChoice *syla_write_bytes(SylaStr *path, SylaBytes *content) {
    FILE *f = fopen(path->p, "wb");
    if (f == NULL) {
        SylaPtrList *pl = syla_ptrlist_of(1, syla_str("cannot open file for writing"));
        return syla_new_choice(syla_str("Err"), pl);
    }
    if (content->len > 0) fwrite(content->data, 1, (size_t)content->len, f);
    fclose(f);
    return syla_new_choice(syla_str("Ok"), syla_ptrlist_new());
}

void syla_print_bytes(SylaBytes *b) {
    printf("<Bytes %lld>\n", b == NULL ? 0 : b->len);
}

/* ---------- output / failure ---------- */

void syla_print_str(SylaStr *s) {
    if (s->len > 0) fwrite(s->p, 1, (size_t)s->len, stdout);
    fputc('\n', stdout);
}

void syla_print_int(long long v) { printf("%lld\n", v); }

void syla_print_bool(int v) { printf("%s\n", v ? "true" : "false"); }
void syla_print_f64(double v) {
    char buf[512];
    syla_fmt_f64(v, buf, sizeof(buf));
    printf("%s\n", buf);
}
void syla_print_char(int v) {
    char buf[8];
    syla_utf8_encode((unsigned int)v, buf);
    printf("%s\n", buf);
}

void syla_die(void) {
    fflush(stdout);
    fputs("Assertion failure: Assertion failed\n", stderr);
    exit(1);
}

/* ---------- choices ---------- */

SylaChoice *syla_new_choice(SylaStr *variant, SylaPtrList *payload) {
    SylaChoice *c = (SylaChoice *)syla_alloc((long long)sizeof(SylaChoice));
    c->variant = variant;
    if (payload == NULL) payload = syla_ptrlist_new();
    c->payload = payload;
    return c;
}

int syla_is_choice(SylaChoice *v, SylaStr *variant) {
    if (v == NULL || v->variant == NULL || variant == NULL) return 0;
    return syla_eq_str(v->variant, variant);
}

void *syla_choice_field(SylaChoice *v, long long i) {
    if (v == NULL || v->payload == NULL) return NULL;
    return syla_ptrlist_at(v->payload, i);
}

void *syla_box_int(long long v) {
    long long *p = (long long *)syla_alloc((long long)sizeof(long long));
    *p = v;
    return (void *)p;
}

void *syla_box_f64(double v) {
    double *p = (double *)syla_alloc((long long)sizeof(double));
    *p = v;
    return (void *)p;
}

/* ---------- sets ---------- */
SylaSetStr *syla_set_str_new(void) {
    SylaSetStr *s = (SylaSetStr *)syla_alloc((long long)sizeof(SylaSetStr));
    s->items = syla_strlist_new();
    return s;
}
long long syla_set_str_len(SylaSetStr *s) { return s->items->len; }
int syla_set_str_is_empty(SylaSetStr *s) { return s->items->len == 0; }
int syla_set_str_contains(SylaSetStr *s, SylaStr *v) {
    for (long long i = 0; i < s->items->len; i++) {
        if (syla_eq_str(s->items->p[i], v)) return 1;
    }
    return 0;
}
int syla_set_str_insert(SylaSetStr *s, SylaStr *v) {
    if (syla_set_str_contains(s, v)) return 0;
    syla_strlist_push(s->items, v);
    return 1;
}
int syla_set_str_remove(SylaSetStr *s, SylaStr *v) {
    for (long long i = 0; i < s->items->len; i++) {
        if (syla_eq_str(s->items->p[i], v)) {
            for (long long j = i; j + 1 < s->items->len; j++) s->items->p[j] = s->items->p[j + 1];
            s->items->len = s->items->len - 1;
            return 1;
        }
    }
    return 0;
}
SylaStrList *syla_set_str_to_list(SylaSetStr *s) {
    SylaStrList *out = syla_strlist_new();
    for (long long i = 0; i < s->items->len; i++) syla_strlist_push(out, s->items->p[i]);
    return out;
}

SylaSetInt *syla_set_int_new(void) {
    SylaSetInt *s = (SylaSetInt *)syla_alloc((long long)sizeof(SylaSetInt));
    s->items = syla_intlist_new();
    return s;
}
long long syla_set_int_len(SylaSetInt *s) { return s->items->len; }
int syla_set_int_is_empty(SylaSetInt *s) { return s->items->len == 0; }
int syla_set_int_contains(SylaSetInt *s, long long v) {
    for (long long i = 0; i < s->items->len; i++) if (s->items->p[i] == v) return 1;
    return 0;
}
int syla_set_int_insert(SylaSetInt *s, long long v) {
    if (syla_set_int_contains(s, v)) return 0;
    syla_intlist_push(s->items, v);
    return 1;
}
int syla_set_int_remove(SylaSetInt *s, long long v) {
    for (long long i = 0; i < s->items->len; i++) {
        if (s->items->p[i] == v) {
            for (long long j = i; j + 1 < s->items->len; j++) s->items->p[j] = s->items->p[j + 1];
            s->items->len = s->items->len - 1;
            return 1;
        }
    }
    return 0;
}
SylaIntList *syla_set_int_to_list(SylaSetInt *s) {
    SylaIntList *out = syla_intlist_new();
    for (long long i = 0; i < s->items->len; i++) syla_intlist_push(out, s->items->p[i]);
    return out;
}

/* ---------- maps (String -> Integer) ---------- */
static unsigned long long syla_fnv1a(SylaStr *k) {
    unsigned long long h = 14695981039346656037ULL;
    if (k && k->p) {
        for (long long i = 0; i < k->len; i++) {
            h ^= (unsigned char)k->p[i];
            h *= 1099511628211ULL;
        }
    }
    return h;
}
static void syla_map_strint_rehash(SylaMapStrInt *m, long long nb) {
    long long *bk = (long long *)syla_alloc(nb * (long long)sizeof(long long));
    syla_tracked_free(m->buckets);
    unsigned long long mask = (unsigned long long)(nb - 1);
    for (long long i = 0; i < m->len; i++) {
        unsigned long long pos = syla_fnv1a(m->keys->p[i]) & mask;
        while (bk[pos] != 0) pos = (pos + 1ULL) & mask;
        bk[pos] = i + 1;
    }
    m->buckets = bk;
    m->bcap = nb;
}
static void syla_map_strint_grow(SylaMapStrInt *m) {
    if (m->len >= m->cap) {
        long long nc = m->cap == 0 ? 16 : m->cap * 2;
        SylaStr **nk = (SylaStr **)syla_alloc(nc * (long long)sizeof(SylaStr *));
        long long *nv = (long long *)syla_alloc(nc * (long long)sizeof(long long));
        for (long long i = 0; i < m->len; i++) { nk[i] = m->keys->p[i]; nv[i] = m->vals[i]; }
        syla_tracked_free(m->keys->p);
        syla_tracked_free(m->vals);
        m->keys->p = nk;
        m->keys->cap = nc;
        m->vals = nv;
        m->cap = nc;
    }
    if (m->bcap == 0 || (m->len + 1) * 2 > m->bcap) {
        long long nb = m->bcap == 0 ? 32 : m->bcap * 2;
        while (nb < (m->len + 1) * 2) nb *= 2;
        syla_map_strint_rehash(m, nb);
    }
}
SylaMapStrInt *syla_map_strint_new(void) {
    SylaMapStrInt *m = (SylaMapStrInt *)syla_alloc((long long)sizeof(SylaMapStrInt));
    m->keys = syla_strlist_new();
    m->vals = NULL;
    m->buckets = NULL;
    m->len = 0;
    m->cap = 0;
    m->bcap = 0;
    syla_map_strint_grow(m);
    return m;
}
long long syla_map_strint_len(SylaMapStrInt *m) { return m->len; }
int syla_map_strint_is_empty(SylaMapStrInt *m) { return m->len == 0; }
static long long syla_map_strint_find(SylaMapStrInt *m, SylaStr *k) {
    if (m->bcap <= 0 || m->buckets == NULL) {
        for (long long i = 0; i < m->len; i++) if (syla_eq_str(m->keys->p[i], k)) return i;
        return -1;
    }
    unsigned long long mask = (unsigned long long)(m->bcap - 1);
    unsigned long long pos = syla_fnv1a(k) & mask;
    for (long long probe = 0; probe < m->bcap; probe++) {
        long long slot = m->buckets[pos];
        if (slot == 0) return -1;
        if (slot > 0) {
            long long idx = slot - 1;
            if (idx < m->len && syla_eq_str(m->keys->p[idx], k)) return idx;
        }
        pos = (pos + 1ULL) & mask;
    }
    return -1;
}
int syla_map_strint_contains_key(SylaMapStrInt *m, SylaStr *k) {
    return syla_map_strint_find(m, k) >= 0;
}
SylaChoice *syla_map_strint_get(SylaMapStrInt *m, SylaStr *k) {
    long long i = syla_map_strint_find(m, k);
    if (i < 0) return syla_new_choice(syla_str("None"), syla_ptrlist_new());
    return syla_new_choice(syla_str("Some"), syla_ptrlist_of(1, syla_box_int(m->vals[i])));
}
void syla_map_strint_insert(SylaMapStrInt *m, SylaStr *k, long long v) {
    long long i = syla_map_strint_find(m, k);
    if (i >= 0) { m->vals[i] = v; return; }
    syla_map_strint_grow(m);
    long long idx = m->len;
    m->keys->p[idx] = k;
    m->keys->len = idx + 1;
    m->vals[idx] = v;
    m->len = idx + 1;
    unsigned long long mask = (unsigned long long)(m->bcap - 1);
    unsigned long long pos = syla_fnv1a(k) & mask;
    while (m->buckets[pos] > 0) pos = (pos + 1ULL) & mask;
    m->buckets[pos] = idx + 1;
}
SylaChoice *syla_map_strint_remove(SylaMapStrInt *m, SylaStr *k) {
    long long i = syla_map_strint_find(m, k);
    if (i < 0) return syla_new_choice(syla_str("None"), syla_ptrlist_new());
    SylaChoice *out = syla_new_choice(syla_str("Some"), syla_ptrlist_of(1, syla_box_int(m->vals[i])));
    for (long long j = i; j + 1 < m->len; j++) {
        m->keys->p[j] = m->keys->p[j + 1];
        m->vals[j] = m->vals[j + 1];
    }
    m->len = m->len - 1;
    m->keys->len = m->len;
    if (m->bcap > 0) syla_map_strint_rehash(m, m->bcap);
    return out;
}
SylaStrList *syla_map_strint_keys(SylaMapStrInt *m) {
    SylaStrList *out = syla_strlist_new();
    for (long long i = 0; i < m->len; i++) syla_strlist_push(out, m->keys->p[i]);
    return out;
}
SylaIntList *syla_map_strint_values(SylaMapStrInt *m) {
    SylaIntList *out = syla_intlist_new();
    for (long long i = 0; i < m->len; i++) syla_intlist_push(out, m->vals[i]);
    return out;
}
SylaPtrList *syla_map_strint_entries(SylaMapStrInt *m) {
    SylaPtrList *out = syla_ptrlist_new();
    for (long long i = 0; i < m->len; i++) {
        SylaPtrList *pair = syla_ptrlist_of(2, (void *)m->keys->p[i], syla_box_int(m->vals[i]));
        syla_ptrlist_push(out, (void *)pair);
    }
    return out;
}

long long syla_unbox_int(void *p) { return p ? *(long long *)p : 0; }
double syla_unbox_f64(void *p) { return p ? *(double *)p : 0.0; }

/* ---------- foreign function interface (Phase G) ---------- */
SylaStr *syla_str_from_cstr(const char *p) {
    if (p == NULL) return syla_str("");
    return syla_str(p);
}

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
typedef HMODULE syla_dl_t;
static syla_dl_t syla_dl_open(const char *path) { return LoadLibraryA(path); }
static void *syla_dl_sym(syla_dl_t h, const char *sym) { return (void *)GetProcAddress(h, sym); }
#else
#include <dlfcn.h>
typedef void *syla_dl_t;
static syla_dl_t syla_dl_open(const char *path) { return dlopen(path, RTLD_LAZY); }
static void *syla_dl_sym(syla_dl_t h, const char *sym) { return dlsym(h, sym); }
#endif

static struct {
    char *path;
    syla_dl_t handle;
} g_ffi_libs[64];
static int g_ffi_lib_count = 0;

void *syla_ffi_sym(SylaStr *lib, SylaStr *sym) {
    const char *lp = lib && lib->p ? lib->p : "";
    const char *sp = sym && sym->p ? sym->p : "";
    syla_dl_t h = NULL;
    for (int i = 0; i < g_ffi_lib_count; i++) {
        if (strcmp(g_ffi_libs[i].path, lp) == 0) {
            h = g_ffi_libs[i].handle;
            break;
        }
    }
    if (h == NULL) {
        h = syla_dl_open(lp);
        if (h == NULL) {
            fflush(stdout);
            fprintf(stderr, "runtime error: failed to load foreign library '%s'\n", lp);
            exit(1);
        }
        if (g_ffi_lib_count < 64) {
            size_t len = strlen(lp);
            char *cp = (char *)syla_alloc((long long)(len + 1));
            memcpy(cp, lp, len + 1);
            g_ffi_libs[g_ffi_lib_count].path = cp;
            g_ffi_libs[g_ffi_lib_count].handle = h;
            g_ffi_lib_count++;
        }
    }
    void *fn = syla_dl_sym(h, sp);
    if (fn == NULL) {
        fflush(stdout);
        fprintf(stderr, "runtime error: failed to resolve foreign symbol '%s' in '%s'\n", sp, lp);
        exit(1);
    }
    return fn;
}

/* ---------- general Map<K, V> and Set<T> (Phase M3) ---------- */
static unsigned long long syla_gen_hash(long long kind, void *k) {
    if (kind == 1) return syla_fnv1a((SylaStr *)k);
    unsigned long long h = 14695981039346656037ULL;
    unsigned long long v = 0;
    if (kind == 0 || kind == 2) {
        if (k) memcpy(&v, k, sizeof(v));
    } else {
        v = (unsigned long long)(size_t)k;
    }
    for (int i = 0; i < 8; i++) {
        h ^= (v & 0xffULL);
        h *= 1099511628211ULL;
        v >>= 8;
    }
    return h;
}

static int syla_gen_eq(long long kind, void *a, void *b) {
    if (kind == 1) return syla_eq_str((SylaStr *)a, (SylaStr *)b);
    if (kind == 0) return syla_unbox_int(a) == syla_unbox_int(b);
    if (kind == 2) return syla_unbox_f64(a) == syla_unbox_f64(b);
    return a == b;
}

static void syla_genmap_rehash(SylaGenMap *m, long long nb) {
    long long *buckets = (long long *)syla_alloc((long long)(sizeof(long long) * (size_t)nb));
    syla_tracked_free(m->buckets);
    memset(buckets, 0, sizeof(long long) * (size_t)nb);
    unsigned long long mask = (unsigned long long)(nb - 1);
    for (long long i = 0; i < m->len; i++) {
        unsigned long long pos = syla_gen_hash(m->k_kind, m->keys[i]) & mask;
        while (buckets[pos] > 0) pos = (pos + 1ULL) & mask;
        buckets[pos] = i + 1;
    }
    m->buckets = buckets;
    m->bcap = nb;
}

static void syla_genmap_grow(SylaGenMap *m) {
    if (m->len >= m->cap) {
        long long ncap = m->cap ? m->cap * 2 : 16;
        void **nk = (void **)syla_alloc((long long)(sizeof(void *) * (size_t)ncap));
        void **nv = (void **)syla_alloc((long long)(sizeof(void *) * (size_t)ncap));
        if (m->keys && m->len > 0) memcpy(nk, m->keys, sizeof(void *) * (size_t)m->len);
        if (m->vals && m->len > 0) memcpy(nv, m->vals, sizeof(void *) * (size_t)m->len);
        syla_tracked_free(m->keys);
        syla_tracked_free(m->vals);
        m->keys = nk;
        m->vals = nv;
        m->cap = ncap;
    }
    if (m->bcap == 0 || (m->len + 1) * 2 >= m->bcap) {
        long long nb = m->bcap ? m->bcap * 2 : 32;
        syla_genmap_rehash(m, nb);
    }
}

static long long syla_genmap_find(SylaGenMap *m, void *k) {
    if (!m || m->len == 0 || m->bcap == 0) return -1;
    unsigned long long mask = (unsigned long long)(m->bcap - 1);
    unsigned long long pos = syla_gen_hash(m->k_kind, k) & mask;
    for (;;) {
        long long b = m->buckets[pos];
        if (b == 0) return -1;
        long long idx = b - 1;
        if (syla_gen_eq(m->k_kind, m->keys[idx], k)) return idx;
        pos = (pos + 1ULL) & mask;
    }
}

SylaGenMap *syla_genmap_new(long long k_kind) {
    SylaGenMap *m = (SylaGenMap *)syla_alloc(sizeof(SylaGenMap));
    m->keys = NULL;
    m->vals = NULL;
    m->buckets = NULL;
    m->len = 0;
    m->cap = 0;
    m->bcap = 0;
    m->k_kind = k_kind;
    return m;
}
long long syla_genmap_len(SylaGenMap *m) { return m ? m->len : 0; }
int syla_genmap_is_empty(SylaGenMap *m) { return !m || m->len == 0; }
int syla_genmap_contains_key(SylaGenMap *m, void *k) { return syla_genmap_find(m, k) >= 0; }
SylaChoice *syla_genmap_get(SylaGenMap *m, void *k) {
    long long i = syla_genmap_find(m, k);
    if (i < 0) return syla_new_choice(syla_str("None"), syla_ptrlist_new());
    return syla_new_choice(syla_str("Some"), syla_ptrlist_of(1, m->vals[i]));
}
void syla_genmap_insert(SylaGenMap *m, void *k, void *v) {
    long long i = syla_genmap_find(m, k);
    if (i >= 0) { m->vals[i] = v; return; }
    syla_genmap_grow(m);
    long long idx = m->len;
    m->keys[idx] = k;
    m->vals[idx] = v;
    m->len = idx + 1;
    unsigned long long mask = (unsigned long long)(m->bcap - 1);
    unsigned long long pos = syla_gen_hash(m->k_kind, k) & mask;
    while (m->buckets[pos] > 0) pos = (pos + 1ULL) & mask;
    m->buckets[pos] = idx + 1;
}
SylaChoice *syla_genmap_remove(SylaGenMap *m, void *k) {
    long long i = syla_genmap_find(m, k);
    if (i < 0) return syla_new_choice(syla_str("None"), syla_ptrlist_new());
    SylaChoice *out = syla_new_choice(syla_str("Some"), syla_ptrlist_of(1, m->vals[i]));
    for (long long j = i; j + 1 < m->len; j++) {
        m->keys[j] = m->keys[j + 1];
        m->vals[j] = m->vals[j + 1];
    }
    m->len = m->len - 1;
    if (m->bcap > 0) syla_genmap_rehash(m, m->bcap);
    return out;
}
SylaStrList *syla_genmap_keys_str(SylaGenMap *m) {
    SylaStrList *out = syla_strlist_new();
    for (long long i = 0; i < (m ? m->len : 0); i++) syla_strlist_push(out, (SylaStr *)m->keys[i]);
    return out;
}
SylaIntList *syla_genmap_keys_int(SylaGenMap *m) {
    SylaIntList *out = syla_intlist_new();
    for (long long i = 0; i < (m ? m->len : 0); i++) syla_intlist_push(out, syla_unbox_int(m->keys[i]));
    return out;
}
SylaPtrList *syla_genmap_keys_ptr(SylaGenMap *m) {
    SylaPtrList *out = syla_ptrlist_new();
    for (long long i = 0; i < (m ? m->len : 0); i++) syla_ptrlist_push(out, m->keys[i]);
    return out;
}
SylaStrList *syla_genmap_vals_str(SylaGenMap *m) {
    SylaStrList *out = syla_strlist_new();
    for (long long i = 0; i < (m ? m->len : 0); i++) syla_strlist_push(out, (SylaStr *)m->vals[i]);
    return out;
}
SylaIntList *syla_genmap_vals_int(SylaGenMap *m) {
    SylaIntList *out = syla_intlist_new();
    for (long long i = 0; i < (m ? m->len : 0); i++) syla_intlist_push(out, syla_unbox_int(m->vals[i]));
    return out;
}
SylaPtrList *syla_genmap_vals_ptr(SylaGenMap *m) {
    SylaPtrList *out = syla_ptrlist_new();
    for (long long i = 0; i < (m ? m->len : 0); i++) syla_ptrlist_push(out, m->vals[i]);
    return out;
}
SylaPtrList *syla_genmap_entries(SylaGenMap *m) {
    SylaPtrList *out = syla_ptrlist_new();
    for (long long i = 0; i < (m ? m->len : 0); i++) {
        SylaPtrList *pair = syla_ptrlist_of(2, m->keys[i], m->vals[i]);
        syla_ptrlist_push(out, (void *)pair);
    }
    return out;
}

SylaGenSet *syla_genset_new(long long kind) {
    SylaGenSet *s = (SylaGenSet *)syla_alloc(sizeof(SylaGenSet));
    s->items = syla_ptrlist_new();
    s->kind = kind;
    return s;
}
long long syla_genset_len(SylaGenSet *s) { return s ? s->items->len : 0; }
int syla_genset_is_empty(SylaGenSet *s) { return !s || s->items->len == 0; }
int syla_genset_contains(SylaGenSet *s, void *v) {
    if (!s) return 0;
    for (long long i = 0; i < s->items->len; i++) {
        if (syla_gen_eq(s->kind, s->items->p[i], v)) return 1;
    }
    return 0;
}
int syla_genset_insert(SylaGenSet *s, void *v) {
    if (syla_genset_contains(s, v)) return 0;
    syla_ptrlist_push(s->items, v);
    return 1;
}
int syla_genset_remove(SylaGenSet *s, void *v) {
    if (!s) return 0;
    for (long long i = 0; i < s->items->len; i++) {
        if (syla_gen_eq(s->kind, s->items->p[i], v)) {
            for (long long j = i; j + 1 < s->items->len; j++) s->items->p[j] = s->items->p[j + 1];
            s->items->len -= 1;
            return 1;
        }
    }
    return 0;
}
SylaPtrList *syla_genset_to_list(SylaGenSet *s) {
    SylaPtrList *out = syla_ptrlist_new();
    if (!s) return out;
    for (long long i = 0; i < s->items->len; i++) syla_ptrlist_push(out, s->items->p[i]);
    return out;
}
