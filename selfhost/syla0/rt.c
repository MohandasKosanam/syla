/* SYLA/0 bootstrap runtime — implementation. See rt.h for the contract. */
#include "rt.h"

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

/* ---------- allocation ---------- */

void *syla_alloc(long long n) {
    size_t sz = (size_t)(n > 0 ? n : 1);
    void *p = calloc(1, sz);
    if (p == NULL) {
        fputs("syla: out of memory\n", stderr);
        exit(70);
    }
    return p;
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
        l->p = np;
        l->cap = ncap;
    }
    l->p[l->len] = v;
    l->len = l->len + 1;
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

SylaStr *syla_strlist_pop(SylaStrList *l) {
    if (l->len == 0) return syla_str("");
    l->len = l->len - 1;
    return l->p[l->len];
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
        l->p = np;
        l->cap = ncap;
    }
    l->p[l->len] = v;
    l->len = l->len + 1;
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

long long syla_intlist_pop(SylaIntList *l) {
    if (l->len == 0) return 0;
    l->len = l->len - 1;
    return l->p[l->len];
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
        l->p = np;
        l->cap = ncap;
    }
    l->p[l->len] = v;
    l->len = l->len + 1;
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

void *syla_ptrlist_pop(SylaPtrList *l) {
    if (l->len == 0) return NULL;
    l->len = l->len - 1;
    return l->p[l->len];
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
    long long cap = 4096;
    long long len = 0;
    char *buf = (char *)syla_alloc(cap);
    for (;;) {
        if (len + 4096 > cap) {
            long long ncap = cap * 2;
            char *nb = (char *)syla_alloc(ncap);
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

long long syla_optint_unwrap_or(SylaChoice *o, long long dflt) {
    if (syla_is_choice(o, syla_str("Some"))) {
        return *(long long *)syla_choice_field(o, 0);
    }
    return dflt;
}

/* ---------- output / failure ---------- */

void syla_print_str(SylaStr *s) {
    if (s->len > 0) fwrite(s->p, 1, (size_t)s->len, stdout);
    fputc('\n', stdout);
}

void syla_print_int(long long v) { printf("%lld\n", v); }

void syla_print_bool(int v) { printf("%s\n", v ? "true" : "false"); }
void syla_print_f64(double v) { printf("%.17g\n", v); }
void syla_print_char(int v) {
    unsigned int cp = (unsigned int)v;
    char buf[8];
    int n = 0;
    if (cp <= 0x7F) { buf[n++] = (char)cp; }
    else if (cp <= 0x7FF) { buf[n++] = (char)(0xC0 | (cp >> 6)); buf[n++] = (char)(0x80 | (cp & 0x3F)); }
    else if (cp <= 0xFFFF) { buf[n++] = (char)(0xE0 | (cp >> 12)); buf[n++] = (char)(0x80 | ((cp >> 6) & 0x3F)); buf[n++] = (char)(0x80 | (cp & 0x3F)); }
    else { buf[n++] = (char)(0xF0 | (cp >> 18)); buf[n++] = (char)(0x80 | ((cp >> 12) & 0x3F)); buf[n++] = (char)(0x80 | ((cp >> 6) & 0x3F)); buf[n++] = (char)(0x80 | (cp & 0x3F)); }
    buf[n] = '\0';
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
