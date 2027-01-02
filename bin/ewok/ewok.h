/* ewok — Pure-C native CLI & npm-compatible package manager for EwokOS.
 *
 * Single lightweight multi-call binary (/bin/ewok) with BusyBox-style argv[0]
 * aliases (/bin/app, /bin/widget, /bin/service, /bin/skill, /bin/window,
 * /bin/desktop) and Git-style external subcommand extension (/bin/ewok-<name>).
 *
 * Agent-friendly:
 *   - Unified WebOS JSON envelope (`{ ok, data?, error?, meta? }`)
 *   - Machine-readable `ewok help [path...] --schema`
 *   - Zero-quote argument styles (`--key val`, `key=val`, `-p <json>`, `--stdin`)
 */
#ifndef EWOK_CLI_H
#define EWOK_CLI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

#ifdef __cplusplus
extern "C" {
#endif

#if defined(__ewokos__) && !defined(EWOK_HAVE_LIBDESK)
#define EWOK_HAVE_LIBDESK 1
#endif

#define EWOK_CLI_VERSION        "0.1.0"
#define EWOK_APPS_DIR           "/apps"
#define EWOK_STAGING_DIR        "/apps/.staging"
#define EWOK_CTRL_DIR           "/tmp/nsh-ctrl"
#define EWOK_ZYGOTE_DIR         "/tmp/nsh.zygote.d"
#define EWOK_ZYGOTE_PID_PATH    "/tmp/nsh.zygote.pid"
#define EWOK_SHELL_CTL_DIR      "/tmp/nsh.shell.d"
#define EWOK_PROCS_DIR          "/tmp/nsh-procs"
#define EWOK_HIBERNATE_DIR      "/tmp/nsh-hibernate"
#define EWOK_PKG_CONF_PATH      "/etc/desk/pkg.json"
#define EWOK_PKG_LOCK_PATH      "/etc/desk/packages.lock.json"
#define EWOK_DEFAULT_REGISTRY   "http://10.0.2.2:4873"
#define EWOK_ZYGOTE_WAKE_TOKEN  0x5A59474Fu

/* Standard exit codes (aligned with WebOS CLI semantics) */
enum {
    EWOK_EXIT_OK        = 0,
    EWOK_EXIT_RUNTIME   = 1,
    EWOK_EXIT_PARAMS    = 2,
    EWOK_EXIT_AMBIGUOUS = 3,
    EWOK_EXIT_STALE     = 4
};

/* ---- dynamic string / JSON builder ---------------------------------------- */

typedef struct {
    char*  data;
    size_t len;
    size_t cap;
    bool   oom;
} jbuf_t;

void jbuf_init(jbuf_t* b, size_t initial_cap);
void jbuf_free(jbuf_t* b);
void jbuf_reset(jbuf_t* b);
void jbuf_putc(jbuf_t* b, char c);
void jbuf_puts(jbuf_t* b, const char* s);
void jbuf_putn(jbuf_t* b, const char* s, size_t n);
void jbuf_printf(jbuf_t* b, const char* fmt, ...);
void jbuf_json_str(jbuf_t* b, const char* s);
void jbuf_json_strn(jbuf_t* b, const char* s, size_t n);
void jbuf_json_kv_str(jbuf_t* b, const char* key, const char* val, bool comma);
void jbuf_json_kv_int(jbuf_t* b, const char* key, int64_t val, bool comma);
void jbuf_json_kv_bool(jbuf_t* b, const char* key, bool val, bool comma);
void jbuf_json_kv_raw(jbuf_t* b, const char* key, const char* raw_json, bool comma);

/* ---- aligned terminal table ----------------------------------------------- */

#define EWOK_TBL_MAX_COLS 10

typedef struct {
    int    ncols;
    int    nrows;
    int    cap_rows;
    char*  headers[EWOK_TBL_MAX_COLS];
    int    widths[EWOK_TBL_MAX_COLS];
    char*** rows;
} ewok_tbl_t;

void ewok_tbl_init(ewok_tbl_t* t, int ncols, const char** headers);
void ewok_tbl_add_row(ewok_tbl_t* t, const char** cells);
void ewok_tbl_print(const ewok_tbl_t* t, FILE* out);
void ewok_tbl_free(ewok_tbl_t* t);

/* ---- parsed CLI context --------------------------------------------------- */

#define EWOK_MAX_POS   32
#define EWOK_MAX_KV    48

typedef struct {
    char* key;
    char* val;
    bool  force_str;
} ewok_kv_t;

typedef struct {
    const char* cmd_path;         /* canonical matched path, e.g. "app list" */
    bool        json_mode;        /* true => unified WebOS JSON envelope */
    bool        raw_mode;         /* --raw */
    bool        quiet;            /* --quiet / -q */
    bool        force;            /* --force / -f */
    bool        schema_mode;      /* --schema */
    bool        all_mode;         /* --all / -a */
    bool        with_optional;    /* --with-optional */
    bool        use_stdin;        /* --stdin */
    const char* target_widget;    /* --widget / --target-widget */
    bool        has_expected_rev;
    int64_t     expected_rev;     /* --expected-revision */
    int         timeout_ms;       /* --timeout */
    const char* payload_json;     /* -p / --payload */
    const char* registry_url;     /* --registry */
    const char* pos[EWOK_MAX_POS];
    int         npos;
    ewok_kv_t   kv[EWOK_MAX_KV];
    int         nkv;
    uint64_t    start_ms;
} ewok_ctx_t;

void ewok_ctx_init(ewok_ctx_t* ctx);
void ewok_ctx_free(ewok_ctx_t* ctx);
const char* ewok_ctx_get_kv(const ewok_ctx_t* ctx, const char* key);
bool ewok_ctx_build_payload_json(const ewok_ctx_t* ctx, jbuf_t* out, char* err, size_t err_cap);
bool ewok_parse_args(int argc, char** argv, int start_idx, ewok_ctx_t* ctx,
                     char* err, size_t err_cap);

/* Unified WebOS-compatible output emitters */
void ewok_emit_ok(const ewok_ctx_t* ctx, const char* data_json, const char* human_text);
void ewok_emit_err(const ewok_ctx_t* ctx, int exit_code, const char* code,
                   const char* message, const char* extra_meta_json);

/* ---- command descriptor table (routing + help + --schema SSOT) ------------ */

typedef struct {
    const char* name;
    const char* type;        /* "string" | "integer" | "boolean" | "object" */
    bool        required;
    bool        positional;
    const char* description;
} ewok_param_spec_t;

typedef int (*ewok_cmd_fn)(const ewok_ctx_t* ctx);

typedef struct {
    const char*              path;        /* e.g. "app list", "pkg install" */
    const char*              summary;
    const char*              usage;
    const ewok_param_spec_t* params;
    int                      nparams;
    bool                     mutating;
    ewok_cmd_fn              handler;
} ewok_cmd_t;

typedef struct {
    const char* alias;
    const char* target;      /* e.g. "install" -> "pkg install" */
} ewok_alias_t;

extern const ewok_cmd_t   EWOK_COMMANDS[];
extern const int          EWOK_COMMAND_COUNT;
extern const ewok_alias_t EWOK_ALIASES[];
extern const int          EWOK_ALIAS_COUNT;

int ewok_dispatch(int argc, char** argv);

/* ---- ready_io.c: race-free VFS, FS helpers, SHA-256 + Base64 -------------- */

uint64_t ewok_now_ms(void);
void     ewok_sleep_ms(uint32_t ms);
bool     ewok_pid_alive(int32_t pid);
bool     ewok_write_ready_file(const char* path, const void* data, size_t len);
bool     ewok_is_ready_file(const char* path);
char*    ewok_read_file(const char* path, size_t* out_len);
bool     ewok_write_file(const char* path, const void* data, size_t len);
bool     ewok_file_exists(const char* path);
bool     ewok_dir_exists(const char* path);
bool     ewok_mkdir_p(const char* path, unsigned mode);
bool     ewok_rm_rf(const char* path);
bool     ewok_copy_file(const char* src, const char* dst);
bool     ewok_copy_dir(const char* src, const char* dst);

void     ewok_sha256(const uint8_t* data, size_t len, uint8_t out_digest[32]);
void     ewok_sha256_hex(const uint8_t* data, size_t len, char out_hex[65]);
void     ewok_base64_encode(const uint8_t* data, size_t len, char* out, size_t out_cap);
void     ewok_sha256_sri(const uint8_t* data, size_t len, char* out, size_t out_cap);
bool     ewok_verify_integrity(const uint8_t* data, size_t len, const char* integrity);

/* ---- registry.c: local /apps/<pkg>/package.json discovery & graph validation -- */

#define EWOK_MAX_ENTITIES   512
#define EWOK_MAX_DEPS       16
#define EWOK_MAX_PACKAGES   256

typedef struct {
    char  id[96];
    char  type[16];          /* "app" | "widget" | "service" | "skill" */
    char  short_id[48];
    char  name[96];
    char  entry[128];
    char  bindings[128];     /* optional explicit relative path, e.g. "binding.json" */
    char  description[256];
    char  pkg_name[96];
    char  pkg_version[32];
    char  pkg_slug[128];     /* "<dir>" or "<cluster>/<sub-entity>" under /apps/ */
    char  pkg_dir[256];      /* /apps/<slug> */
    char  app_type[16];      /* "nsh" | "rust" | "c" */
    bool  standalone;
    bool  native_bin;
    char  depends_on[EWOK_MAX_DEPS][96];
    int   ndepends;
    char  opt_depends[EWOK_MAX_DEPS][96];
    int   nopt_depends;
} ewok_entity_t;

typedef struct {
    char name[96];
    char version[32];
    char slug[128];
    char dir[256];
    char description[256];
    int  entity_count;
} ewok_pkg_t;

typedef struct {
    ewok_entity_t* items;
    int            count;
    int            cap;
    ewok_pkg_t*    pkgs;
    int            pkg_count;
    int            pkg_cap;
} ewok_registry_t;

void ewok_registry_init(ewok_registry_t* reg);
void ewok_registry_free(ewok_registry_t* reg);
bool ewok_registry_scan(ewok_registry_t* reg, const char* apps_root);
const ewok_entity_t* ewok_registry_find(const ewok_registry_t* reg,
                                        const char* query,
                                        const char* type_filter);
const ewok_pkg_t* ewok_registry_find_pkg(const ewok_registry_t* reg, const char* query);
bool ewok_registry_validate_graph(const ewok_registry_t* reg,
                                  char* err, size_t err_cap);
bool ewok_registry_check_reverse_deps(const ewok_registry_t* reg,
                                      const char* pkg_slug,
                                      char* err, size_t err_cap);

/* ---- ctrl_ipc.c: /tmp/nsh-ctrl/ cross-process state & control RPC --------- */

char* ewok_ctrl_list_instances_json(const char* ctrl_dir,
                                    const char* entity_filter,
                                    const char* type_filter,
                                    int* out_count);
int   ewok_ctrl_get_state_json(const char* ctrl_dir,
                               const char* target,
                               const char* type_filter,
                               char** out_json,
                               char* err_code, size_t err_code_cap,
                               char* err_msg, size_t err_msg_cap,
                               char** out_meta_json);
int   ewok_ctrl_send(const char* ctrl_dir,
                     const char* target,
                     const char* type_filter,
                     const char* action,
                     const char* payload_json,
                     const char* target_widget,
                     bool has_expected_rev,
                     int64_t expected_rev,
                     int timeout_ms,
                     char** out_reply_json,
                     char* err_code, size_t err_code_cap,
                     char* err_msg, size_t err_msg_cap,
                     char** out_meta_json);

/* ---- zygote_ipc.c: launch via /tmp/nsh.zygote.d/ & shell control ---------- */

bool ewok_zygote_launch(const char* app_path, const char* app_id_override);
bool ewok_native_launch(const char* bin_path);
bool ewok_shell_send_cmd(const char* json_obj);
bool ewok_shell_call(const char* json_obj, int timeout_ms,
                     int* out_rc, char* err_buf, size_t err_cap);

/* ---- http_tar.c: pure-C HTTP/1.1 client + gzip ustar .tgz extractor ------- */

typedef struct {
    int      status;
    uint8_t* body;
    size_t   body_len;
    char     content_type[64];
    char     error[192];
} ewok_http_resp_t;

void ewok_http_resp_free(ewok_http_resp_t* r);
bool ewok_http_get(const char* url, int timeout_ms, ewok_http_resp_t* out);
void ewok_url_encode_component(const char* s, char* out, size_t out_cap);
bool ewok_extract_tgz_mem(const uint8_t* tgz_data, size_t tgz_len,
                          const char* dest_dir, bool strip_package_prefix,
                          char* err, size_t err_cap);
bool ewok_extract_tgz_file(const char* tgz_path, const char* dest_dir,
                           bool strip_package_prefix,
                           char* err, size_t err_cap);

/* ---- command handlers ----------------------------------------------------- */

/* cmd_entity.c */
int cmd_app_list(const ewok_ctx_t* ctx);
int cmd_widget_list(const ewok_ctx_t* ctx);
int cmd_service_list(const ewok_ctx_t* ctx);
int cmd_skill_list(const ewok_ctx_t* ctx);
int cmd_entity_desc(const ewok_ctx_t* ctx);
int cmd_entity_deps(const ewok_ctx_t* ctx);
int cmd_app_open(const ewok_ctx_t* ctx);
int cmd_widget_open(const ewok_ctx_t* ctx);
int cmd_entity_close(const ewok_ctx_t* ctx);
int cmd_app_instances(const ewok_ctx_t* ctx);
int cmd_widget_instances(const ewok_ctx_t* ctx);
int cmd_app_state(const ewok_ctx_t* ctx);
int cmd_widget_state(const ewok_ctx_t* ctx);
int cmd_app_control(const ewok_ctx_t* ctx);
int cmd_widget_control(const ewok_ctx_t* ctx);
int cmd_skill_read(const ewok_ctx_t* ctx);

/* cmd_pkg.c */
int cmd_pkg_list(const ewok_ctx_t* ctx);
int cmd_pkg_search(const ewok_ctx_t* ctx);
int cmd_pkg_info(const ewok_ctx_t* ctx);
int cmd_pkg_install(const ewok_ctx_t* ctx);
int cmd_pkg_update(const ewok_ctx_t* ctx);
int cmd_pkg_uninstall(const ewok_ctx_t* ctx);
int cmd_pkg_outdated(const ewok_ctx_t* ctx);
int cmd_pkg_verify(const ewok_ctx_t* ctx);
int cmd_pkg_registry(const ewok_ctx_t* ctx);

/* cmd_window.c */
int cmd_window_list(const ewok_ctx_t* ctx);
int cmd_window_focus(const ewok_ctx_t* ctx);
int cmd_window_close(const ewok_ctx_t* ctx);
int cmd_window_minimize(const ewok_ctx_t* ctx);
int cmd_window_maximize(const ewok_ctx_t* ctx);
int cmd_window_restore(const ewok_ctx_t* ctx);
int cmd_window_bounds(const ewok_ctx_t* ctx);
int cmd_window_move(const ewok_ctx_t* ctx);
int cmd_window_resize(const ewok_ctx_t* ctx);

/* cmd_desktop.c */
int cmd_desktop_info(const ewok_ctx_t* ctx);
int cmd_desktop_theme(const ewok_ctx_t* ctx);
int cmd_desktop_wallpaper(const ewok_ctx_t* ctx);
int cmd_desktop_shell(const ewok_ctx_t* ctx);

/* cmd_system.c */
int cmd_system_info(const ewok_ctx_t* ctx);
int cmd_system_procs(const ewok_ctx_t* ctx);
int cmd_system_display(const ewok_ctx_t* ctx);

/* dispatch.c */
int cmd_help(const ewok_ctx_t* ctx);

#ifdef __cplusplus
}
#endif

#endif /* EWOK_CLI_H */
