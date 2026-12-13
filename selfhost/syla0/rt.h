/* SYLA/0 bootstrap runtime — header.
 *
 * This header is the complete host boundary of the self-hosted SYLA/0
 * compiler. Generated C code depends only on the declarations below plus
 * <stdlib.h>/<stdio.h>/<string.h>.
 *
 * Design notes (documented in docs/SELF_HOSTING.md):
 *  - Every heap value is immutable once published; mutation happens through
 *    the list structures and record fields only.
 *  - Values are never freed. The bootstrap runtime is an arena: allocation is
 *    monotonic and reclaimed by process exit. This is a deliberate, documented
 *    property of the bootstrap stage, not of the production SYLA runtime.
 *    Runtime-internal scratch buffers are the exception: they are freed on
 *    every path, including error paths (P1-01). The allocation ceiling counts
 *    live bytes, so an unbounded history with a bounded working set runs fine.
 *  - Strings are byte strings (UTF-8 transparent). Character-indexed
 *    operations are byte-indexed here; they agree with the Stage 0 stdlib for
 *    ASCII input, which is the documented SYLA/0 source alphabet.
 */
#ifndef SYLA0_RT_H
#define SYLA0_RT_H

#include <stddef.h>

typedef struct SylaStr {
    long long len;
    char *p;
} SylaStr;

typedef struct SylaBytes {
    long long len;
    long long cap;
    unsigned char *data;
} SylaBytes;

typedef struct SylaStrList {
    long long len;
    long long cap;
    SylaStr **p;
} SylaStrList;

typedef struct SylaIntList {
    long long len;
    long long cap;
    long long *p;
} SylaIntList;

typedef struct SylaClosure {
    void *fn;
    void *env;
} SylaClosure;

typedef struct SylaPtrList {
    long long len;
    long long cap;
    void **p;
} SylaPtrList;

/* Result<String, String> — used by fs::read_file / fs::write_file. */
typedef struct SylaResStr {
    long long ok;
    SylaStr *s;
} SylaResStr;

/* Result<Integer, String> — used by parse_int. */
typedef struct SylaResInt {
    long long ok;
    long long v;
    SylaStr *e;
} SylaResInt;

/* Option<Integer> — used by text::index_of. */
typedef struct SylaOptInt {
    long long some;
    long long v;
} SylaOptInt;

/* Choice value — tagged variant with a payload pointer list. */
typedef struct SylaChoice {
    SylaStr *variant;
    SylaPtrList *payload;
} SylaChoice;

/* ---------- allocation ---------- */
void *syla_alloc(long long n);

/* Live tracked bytes and the high-water mark (P1-01). The ceiling
 * SYLA_MAX_ALLOC_BYTES bounds live bytes, not total history. */
long long syla_peak_alloc_bytes(void);

/* Release the backing array of a list when its length has dropped far below
 * its capacity (or to zero). Program values inside the list are untouched. */
void syla_strlist_shrink(SylaStrList *l);
void syla_strlist_clear(SylaStrList *l);
void syla_intlist_shrink(SylaIntList *l);
void syla_intlist_clear(SylaIntList *l);
void syla_ptrlist_shrink(SylaPtrList *l);
void syla_ptrlist_clear(SylaPtrList *l);

/* ---------- checked integer division (zero divisor traps) ---------- */
long long syla_div(long long a, long long b);
long long syla_mod(long long a, long long b);

/* ---------- text ---------- */
SylaStr *syla_str(const char *lit);
SylaStr *syla_cat(SylaStr *a, SylaStr *b);
long long syla_len_str(SylaStr *s);
int syla_eq_str(SylaStr *a, SylaStr *b);
SylaStr *syla_substr(SylaStr *s, long long start, long long end);
SylaStr *syla_str_at(SylaStr *s, long long i);
long long syla_index_of(SylaStr *s, SylaStr *sub);
int syla_text_contains(SylaStr *s, SylaStr *sub);
int syla_starts_with(SylaStr *s, SylaStr *p);
int syla_ends_with(SylaStr *s, SylaStr *p);
SylaStrList *syla_split(SylaStr *s, SylaStr *sep);
SylaStr *syla_join(SylaStrList *items, SylaStr *sep);
SylaStr *syla_trim(SylaStr *s);
SylaStr *syla_lower(SylaStr *s);
SylaStr *syla_upper(SylaStr *s);
SylaStr *syla_replace(SylaStr *s, SylaStr *from, SylaStr *to);
SylaStr *syla_repeat(SylaStr *s, long long n);
SylaStr *syla_from_int(long long v);
SylaStr *syla_from_f64(double v);
SylaStr *syla_from_char(int v);
SylaStr *syla_from_bytes(SylaBytes *b);
SylaStr *syla_from_bool(int v);
SylaIntList *syla_text_chars(SylaStr *s);

/* ---------- sets ---------- */
typedef struct { SylaStrList *items; } SylaSetStr;
typedef struct { SylaIntList *items; } SylaSetInt;
SylaSetStr *syla_set_str_new(void);
long long syla_set_str_len(SylaSetStr *s);
int syla_set_str_is_empty(SylaSetStr *s);
int syla_set_str_insert(SylaSetStr *s, SylaStr *v);
int syla_set_str_remove(SylaSetStr *s, SylaStr *v);
int syla_set_str_contains(SylaSetStr *s, SylaStr *v);
SylaStrList *syla_set_str_to_list(SylaSetStr *s);
SylaSetInt *syla_set_int_new(void);
long long syla_set_int_len(SylaSetInt *s);
int syla_set_int_is_empty(SylaSetInt *s);
int syla_set_int_insert(SylaSetInt *s, long long v);
int syla_set_int_remove(SylaSetInt *s, long long v);
int syla_set_int_contains(SylaSetInt *s, long long v);
SylaIntList *syla_set_int_to_list(SylaSetInt *s);

/* ---------- maps (String -> Integer) ---------- */
typedef struct { SylaStrList *keys; long long *vals; long long *buckets; long long len; long long cap; long long bcap; } SylaMapStrInt;
long long syla_alloc_bytes(void);
SylaMapStrInt *syla_map_strint_new(void);
long long syla_map_strint_len(SylaMapStrInt *m);
int syla_map_strint_is_empty(SylaMapStrInt *m);
int syla_map_strint_contains_key(SylaMapStrInt *m, SylaStr *k);
SylaChoice *syla_map_strint_get(SylaMapStrInt *m, SylaStr *k);
void syla_map_strint_insert(SylaMapStrInt *m, SylaStr *k, long long v);
SylaChoice *syla_map_strint_remove(SylaMapStrInt *m, SylaStr *k);
SylaStrList *syla_map_strint_keys(SylaMapStrInt *m);
SylaIntList *syla_map_strint_values(SylaMapStrInt *m);
SylaPtrList *syla_map_strint_entries(SylaMapStrInt *m);

/* ---------- lists ---------- */
SylaStrList *syla_strlist_new(void);
SylaStrList *syla_strlist_of(long long n, ...);
void syla_strlist_push(SylaStrList *l, SylaStr *v);
SylaStr *syla_strlist_at(SylaStrList *l, long long i);
void syla_strlist_set(SylaStrList *l, long long i, SylaStr *v);
int syla_strlist_contains(SylaStrList *l, SylaStr *v);
SylaChoice *syla_strlist_pop_opt(SylaStrList *l);
long long syla_strlist_len(SylaStrList *l);

SylaIntList *syla_intlist_new(void);
SylaIntList *syla_intlist_of(long long n, ...);
void syla_intlist_push(SylaIntList *l, long long v);
long long syla_intlist_at(SylaIntList *l, long long i);
void syla_intlist_set(SylaIntList *l, long long i, long long v);
int syla_intlist_contains(SylaIntList *l, long long v);
SylaChoice *syla_intlist_pop_opt(SylaIntList *l);
long long syla_intlist_len(SylaIntList *l);

SylaPtrList *syla_ptrlist_new(void);
SylaPtrList *syla_ptrlist_of(long long n, ...);
void syla_ptrlist_push(SylaPtrList *l, void *v);
void *syla_ptrlist_at(SylaPtrList *l, long long i);
void syla_ptrlist_set(SylaPtrList *l, long long i, void *v);
SylaChoice *syla_ptrlist_pop_opt(SylaPtrList *l);
long long syla_ptrlist_len(SylaPtrList *l);

/* ---------- host boundary ---------- */
void syla_init_args(int argc, char **argv);
SylaStrList *syla_args(void);
SylaChoice *syla_read_file(SylaStr *path);
SylaChoice *syla_write_file(SylaStr *path, SylaStr *content);
SylaChoice *syla_parse_int(SylaStr *s);
SylaChoice *syla_index_of_opt(SylaStr *s, SylaStr *sub);
int syla_file_exists(SylaStr *path);

/* ---------- choices ---------- */
SylaChoice *syla_new_choice(SylaStr *variant, SylaPtrList *payload);
int syla_is_choice(SylaChoice *v, SylaStr *variant);
void *syla_choice_field(SylaChoice *v, long long i);
void *syla_box_int(long long v);
void *syla_box_f64(double v);
long long syla_unbox_int(void *p);
double syla_unbox_f64(void *p);

/* ---------- results / options ---------- */
SylaStr *syla_resstr_unwrap_or(SylaChoice *r, SylaStr *dflt);
long long syla_resint_unwrap_or(SylaChoice *r, long long dflt);
double syla_resf64_unwrap_or(SylaChoice *r, double dflt);
void *syla_resptr_unwrap_or(SylaChoice *r, void *dflt);
long long syla_optint_unwrap_or(SylaChoice *o, long long dflt);
SylaStr *syla_optstr_unwrap_or(SylaChoice *o, SylaStr *dflt);
double syla_optf64_unwrap_or(SylaChoice *o, double dflt);
void *syla_optptr_unwrap_or(SylaChoice *o, void *dflt);

/* ---------- output / failure ---------- */
void syla_print_str(SylaStr *s);
void syla_print_int(long long v);
void syla_print_bool(int v);
void syla_print_f64(double v);
void syla_print_char(int v);
void syla_print_bytes(SylaBytes *b);
void syla_die(void);

/* ---------- bytes ---------- */
SylaBytes *syla_bytes_empty(void);
SylaBytes *syla_bytes_from_text(SylaStr *s);
SylaStr *syla_bytes_hex(SylaBytes *b);
SylaChoice *syla_bytes_from_hex(SylaStr *hex);
SylaIntList *syla_bytes_to_list(SylaBytes *b);
SylaChoice *syla_bytes_from_list(SylaIntList *vals);
SylaBytes *syla_bytes_concat(SylaBytes *a, SylaBytes *b);
SylaChoice *syla_bytes_slice(SylaBytes *b, long long start, long long end);
SylaChoice *syla_bytes_to_text(SylaBytes *b);
SylaChoice *syla_bytes_get_opt(SylaBytes *b, long long i);
SylaChoice *syla_read_bytes(SylaStr *path);
SylaChoice *syla_write_bytes(SylaStr *path, SylaBytes *content);
long long syla_bytes_len(SylaBytes *b);

/* ---------- foreign function interface (Phase G) ---------- */
SylaStr *syla_str_from_cstr(const char *p);
void *syla_ffi_sym(SylaStr *lib, SylaStr *sym);

/* ---------- general Map<K, V> and Set<T> (Phase M3) ---------- */
typedef struct {
    void **keys;
    void **vals;
    long long *buckets;
    long long len;
    long long cap;
    long long bcap;
    long long k_kind; /* 0=int/bool/char boxed, 1=SylaStr*, 2=float boxed, 3=ptr */
} SylaGenMap;

SylaGenMap *syla_genmap_new(long long k_kind);
long long syla_genmap_len(SylaGenMap *m);
int syla_genmap_is_empty(SylaGenMap *m);
int syla_genmap_contains_key(SylaGenMap *m, void *k);
SylaChoice *syla_genmap_get(SylaGenMap *m, void *k);
void syla_genmap_insert(SylaGenMap *m, void *k, void *v);
SylaChoice *syla_genmap_remove(SylaGenMap *m, void *k);
SylaStrList *syla_genmap_keys_str(SylaGenMap *m);
SylaIntList *syla_genmap_keys_int(SylaGenMap *m);
SylaPtrList *syla_genmap_keys_ptr(SylaGenMap *m);
SylaStrList *syla_genmap_vals_str(SylaGenMap *m);
SylaIntList *syla_genmap_vals_int(SylaGenMap *m);
SylaPtrList *syla_genmap_vals_ptr(SylaGenMap *m);
SylaPtrList *syla_genmap_entries(SylaGenMap *m);

typedef struct {
    SylaPtrList *items;
    long long kind;
} SylaGenSet;

SylaGenSet *syla_genset_new(long long kind);
long long syla_genset_len(SylaGenSet *s);
int syla_genset_is_empty(SylaGenSet *s);
int syla_genset_contains(SylaGenSet *s, void *v);
int syla_genset_insert(SylaGenSet *s, void *v);
int syla_genset_remove(SylaGenSet *s, void *v);
SylaPtrList *syla_genset_to_list(SylaGenSet *s);

#endif /* SYLA0_RT_H */
