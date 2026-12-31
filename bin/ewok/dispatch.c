/* dispatch.c — Single-Source-of-Truth command descriptor table, BusyBox-style
 * argv[0] multi-call routing, npm verb aliases, Git-style external plugin
 * fallback (/bin/ewok-<subcmd>), /bin/shell-safe arg parser, and `help --schema`. */
#include "ewok.h"
#include "jdom.h"

#include <ctype.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <unistd.h>

/* ---- Parameter specs ------------------------------------------------------ */

static const ewok_param_spec_t P_ENTITY_ID[] = {
    { "id", "string", true, true, "Entity ID (e.g. os.widget.Weather) or short name" }
};
static const ewok_param_spec_t P_OPT_ENTITY[] = {
    { "id", "string", false, true, "Optional entity ID or short name filter" }
};
static const ewok_param_spec_t P_CONTROL[] = {
    { "target", "string", true, true, "Entity ID, short name, or exact instanceId" },
    { "action", "string", true, true, "Action name (e.g. setCity, setScene, increment)" },
    { "params", "object", false, false, "Action params via --key val, key=val, -p json, or --stdin" }
};
static const ewok_param_spec_t P_PKG_SPEC[] = {
    { "spec", "string", true, true, "npm package (@ewok/clock[@ver]), entity ID, .tgz path, or directory" }
};
static const ewok_param_spec_t P_PKG_QUERY[] = {
    { "query", "string", false, true, "Search query string (optional, empty lists all)" }
};
static const ewok_param_spec_t P_PKG_REG[] = {
    { "subcmd", "string", false, true, "get | set | list | ping" },
    { "url",    "string", false, true, "Registry base URL (when subcmd=set)" }
};
static const ewok_param_spec_t P_WIN_ID[] = {
    { "winId", "integer", true, true, "Numeric deskd window ID" }
};
static const ewok_param_spec_t P_WIN_MOVE[] = {
    { "winId", "integer", true, true, "Numeric deskd window ID" },
    { "x",     "integer", true, true, "Target X coordinate" },
    { "y",     "integer", true, true, "Target Y coordinate" }
};
static const ewok_param_spec_t P_WIN_RESIZE[] = {
    { "winId", "integer", true, true, "Numeric deskd window ID" },
    { "w",     "integer", true, true, "Target width in pixels" },
    { "h",     "integer", true, true, "Target height in pixels" }
};
static const ewok_param_spec_t P_WIN_BOUNDS[] = {
    { "winId", "integer", true,  true, "Numeric deskd window ID" },
    { "x",     "integer", false, true, "Optional new X" },
    { "y",     "integer", false, true, "Optional new Y" },
    { "w",     "integer", false, true, "Optional new width" },
    { "h",     "integer", false, true, "Optional new height" }
};

/* ---- Master command table (routing + help + --schema SSOT) ---------------- */

const ewok_cmd_t EWOK_COMMANDS[] = {
    /* app */
    { "app list",      "List installed applications",              "ewok app list [--json]",                   NULL, 0, false, cmd_app_list },
    { "app desc",      "Inspect application metadata & status",    "ewok app desc <id>",                       P_ENTITY_ID, 1, false, cmd_entity_desc },
    { "app deps",      "Show application dependencies",            "ewok app deps <id>",                       P_ENTITY_ID, 1, false, cmd_entity_deps },
    { "app open",      "Launch an application via Zygote",         "ewok app open <id>",                       P_ENTITY_ID, 1, true,  cmd_app_open },
    { "app close",     "Close running application instance(s)",    "ewok app close <id|instanceId>",           P_ENTITY_ID, 1, true,  cmd_entity_close },
    { "app instances", "List live running application instances",  "ewok app instances [id]",                  P_OPT_ENTITY, 1, false, cmd_app_instances },
    { "app state",     "Read live state + hosted[] of an app",     "ewok app state <id|instanceId>",           P_ENTITY_ID, 1, false, cmd_app_state },
    { "app control",   "Send control action to a running app",     "ewok app control <target> <action> [kv]",  P_CONTROL, 3, true,  cmd_app_control },
    { "app install",   "Install an app package (alias: pkg install)", "ewok app install <spec>",               P_PKG_SPEC, 1, true,  cmd_pkg_install },
    { "app update",    "Update an app package (alias: pkg update)",   "ewok app update [pkg]",                 P_OPT_ENTITY, 1, true, cmd_pkg_update },
    { "app uninstall", "Uninstall an app package",                    "ewok app uninstall <pkg> [--force]",    P_PKG_SPEC, 1, true,  cmd_pkg_uninstall },

    /* widget */
    { "widget list",      "List installed widgets",                "ewok widget list [--json]",                NULL, 0, false, cmd_widget_list },
    { "widget desc",      "Inspect widget metadata & status",      "ewok widget desc <id>",                    P_ENTITY_ID, 1, false, cmd_entity_desc },
    { "widget deps",      "Show widget dependencies",              "ewok widget deps <id>",                    P_ENTITY_ID, 1, false, cmd_entity_deps },
    { "widget open",      "Launch a standalone widget",            "ewok widget open <id> [--force]",          P_ENTITY_ID, 1, true,  cmd_widget_open },
    { "widget close",     "Close running widget instance(s)",      "ewok widget close <id|instanceId>",        P_ENTITY_ID, 1, true,  cmd_entity_close },
    { "widget instances", "List live running widget instances",    "ewok widget instances [id]",               P_OPT_ENTITY, 1, false, cmd_widget_instances },
    { "widget state",     "Read live state of a widget",           "ewok widget state <id|instanceId>",        P_ENTITY_ID, 1, false, cmd_widget_state },
    { "widget control",   "Send control action to a widget",       "ewok widget control <target> <action> [kv]", P_CONTROL, 3, true, cmd_widget_control },
    { "widget install",   "Install a widget package",              "ewok widget install <spec>",               P_PKG_SPEC, 1, true,  cmd_pkg_install },
    { "widget update",    "Update a widget package",               "ewok widget update [pkg]",                 P_OPT_ENTITY, 1, true,  cmd_pkg_update },
    { "widget uninstall", "Uninstall a widget package",            "ewok widget uninstall <pkg> [--force]",    P_PKG_SPEC, 1, true,  cmd_pkg_uninstall },

    /* service */
    { "service list",      "List installed services",              "ewok service list [--json]",               NULL, 0, false, cmd_service_list },
    { "service desc",      "Inspect service metadata",             "ewok service desc <id>",                   P_ENTITY_ID, 1, false, cmd_entity_desc },
    { "service deps",      "Show service dependencies",            "ewok service deps <id>",                   P_ENTITY_ID, 1, false, cmd_entity_deps },
    { "service install",   "Install a service package",            "ewok service install <spec>",              P_PKG_SPEC, 1, true,  cmd_pkg_install },
    { "service uninstall", "Uninstall a service package",          "ewok service uninstall <pkg>",             P_PKG_SPEC, 1, true,  cmd_pkg_uninstall },

    /* skill */
    { "skill list", "List installed agent skills",                 "ewok skill list [--json]",                 NULL, 0, false, cmd_skill_list },
    { "skill desc", "Inspect skill metadata",                      "ewok skill desc <id>",                     P_ENTITY_ID, 1, false, cmd_entity_desc },
    { "skill read", "Read SKILL.md markdown instructions",         "ewok skill read <id>",                     P_ENTITY_ID, 1, false, cmd_skill_read },

    /* pkg (npm-compatible package manager) */
    { "pkg list",      "List all installed packages",              "ewok pkg list [--json]",                   NULL, 0, false, cmd_pkg_list },
    { "pkg search",    "Search packages in configured registry",   "ewok pkg search [query]",                  P_PKG_QUERY, 1, false, cmd_pkg_search },
    { "pkg info",      "Inspect remote package packument",         "ewok pkg info <pkg>",                      P_PKG_SPEC, 1, false, cmd_pkg_info },
    { "pkg install",   "Install package(s) from registry or file", "ewok pkg install <spec...> [--with-optional]", P_PKG_SPEC, 1, true, cmd_pkg_install },
    { "pkg update",    "Update installed package(s) to latest",    "ewok pkg update [pkg...]",                 P_OPT_ENTITY, 1, true, cmd_pkg_update },
    { "pkg uninstall", "Uninstall package & close its windows",    "ewok pkg uninstall <pkg> [--force]",       P_PKG_SPEC, 1, true,  cmd_pkg_uninstall },
    { "pkg outdated",  "List packages with newer registry version","ewok pkg outdated",                        NULL, 0, false, cmd_pkg_outdated },
    { "pkg verify",    "Validate all package.json & entity graph", "ewok pkg verify",                          NULL, 0, false, cmd_pkg_verify },
    { "pkg registry",  "Get, set, or ping package registry URL",   "ewok pkg registry [get|set <url>|ping]",   P_PKG_REG, 2, false, cmd_pkg_registry },

    /* window */
    { "window list",     "List windows managed by deskd",          "ewok window list [--all] [--json]",        NULL, 0, false, cmd_window_list },
    { "window focus",    "Activate and focus a window",            "ewok window focus <winId>",                P_WIN_ID, 1, true,  cmd_window_focus },
    { "window close",    "Request graceful close of a window",     "ewok window close <winId>",                P_WIN_ID, 1, true,  cmd_window_close },
    { "window minimize", "Minimize a window",                      "ewok window minimize <winId>",             P_WIN_ID, 1, true,  cmd_window_minimize },
    { "window maximize", "Maximize a window",                      "ewok window maximize <winId>",             P_WIN_ID, 1, true,  cmd_window_maximize },
    { "window restore",  "Restore window to normal state",         "ewok window restore <winId>",              P_WIN_ID, 1, true,  cmd_window_restore },
    { "window bounds",   "Query or set window bounds (x y w h)",   "ewok window bounds <winId> [x y w h]",     P_WIN_BOUNDS, 5, false, cmd_window_bounds },
    { "window move",     "Move window to (x, y)",                  "ewok window move <winId> <x> <y>",         P_WIN_MOVE, 3, true,  cmd_window_move },
    { "window resize",   "Resize window to (w, h)",                "ewok window resize <winId> <w> <h>",       P_WIN_RESIZE, 3, true,  cmd_window_resize },

    /* desktop */
    { "desktop info",      "Show display, theme & window summary", "ewok desktop info [--json]",               NULL, 0, false, cmd_desktop_info },
    { "desktop theme",     "Get, list, or set desktop theme",      "ewok desktop theme [list|get|set <name>]", NULL, 0, false, cmd_desktop_theme },
    { "desktop wallpaper", "List or set desktop wallpaper",        "ewok desktop wallpaper [list|set <path>]", NULL, 0, false, cmd_desktop_wallpaper },
    { "desktop shell",     "Switch desktop shell profile",         "ewok desktop shell <desktop|desktop-mobile>", NULL, 0, true, cmd_desktop_shell },

    /* system */
    { "system info",    "Show EwokOS version, uptime & counts",    "ewok system info [--json]",                NULL, 0, false, cmd_system_info },
    { "system procs",   "List running kernel processes",           "ewok system procs [--json]",               NULL, 0, false, cmd_system_procs },
    { "system display", "Show or set primary display geometry",    "ewok system display [--mode WxH] [--json]", NULL, 0, false, cmd_system_display },

    /* help */
    { "help", "Show command help or machine-readable --schema",    "ewok help [path...] [--schema]",           NULL, 0, false, cmd_help }
};

const int EWOK_COMMAND_COUNT = (int)(sizeof(EWOK_COMMANDS) / sizeof(EWOK_COMMANDS[0]));

/* Top-level npm-style verb aliases (zero collision with noun namespaces) */
const ewok_alias_t EWOK_ALIASES[] = {
    { "install",   "pkg install"   },
    { "i",         "pkg install"   },
    { "add",       "pkg install"   },
    { "uninstall", "pkg uninstall" },
    { "rm",        "pkg uninstall" },
    { "remove",    "pkg uninstall" },
    { "update",    "pkg update"    },
    { "up",        "pkg update"    },
    { "search",    "pkg search"    },
    { "info",      "pkg info"      },
    { "outdated",  "pkg outdated"  },
    { "verify",    "pkg verify"    },
    { "ls",        "pkg list"      }
};

const int EWOK_ALIAS_COUNT = (int)(sizeof(EWOK_ALIASES) / sizeof(EWOK_ALIASES[0]));

/* ---- Context & /bin/shell-safe Argument Parser ---------------------------- */

void ewok_ctx_init(ewok_ctx_t* ctx) {
    memset(ctx, 0, sizeof(*ctx));
    ctx->start_ms = ewok_now_ms();
    ctx->timeout_ms = 0;
    const char* env_out = getenv("EWOK_OUTPUT");
    if (env_out && strcasecmp(env_out, "json") == 0) {
        ctx->json_mode = true;
    } else if (!isatty(STDOUT_FILENO)) {
        /* Keep human output when stdout is serial/pipe unless EWOK_OUTPUT=json or --json;
         * EwokOS serial console often reports isatty()==0, so default to human unless explicit. */
        ctx->json_mode = false;
    }
}

void ewok_ctx_free(ewok_ctx_t* ctx) {
    for (int i = 0; i < ctx->nkv; i++) {
        free(ctx->kv[i].key);
        free(ctx->kv[i].val);
    }
    memset(ctx, 0, sizeof(*ctx));
}

static char* dup_str(const char* s) {
    size_t n = strlen(s);
    char* p = (char*)malloc(n + 1);
    if (p) memcpy(p, s, n + 1);
    return p;
}

static void add_kv(ewok_ctx_t* ctx, const char* k, const char* v, bool force_str) {
    if (ctx->nkv >= EWOK_MAX_KV) return;
    ctx->kv[ctx->nkv].key = dup_str(k);
    ctx->kv[ctx->nkv].val = dup_str(v);
    ctx->kv[ctx->nkv].force_str = force_str;
    ctx->nkv++;
}

const char* ewok_ctx_get_kv(const ewok_ctx_t* ctx, const char* key) {
    for (int i = 0; i < ctx->nkv; i++) {
        if (strcmp(ctx->kv[i].key, key) == 0) return ctx->kv[i].val;
    }
    return NULL;
}

/* Strip accidental single quotes preserved by EwokOS /bin/shell */
static const char* strip_shell_quotes(const char* s, char* buf, size_t cap) {
    size_t n = strlen(s);
    if (n >= 2 && s[0] == '\'' && s[n - 1] == '\'' && n - 2 < cap) {
        memcpy(buf, s + 1, n - 2);
        buf[n - 2] = '\0';
        return buf;
    }
    return s;
}

bool ewok_parse_args(int argc, char** argv, int start_idx, ewok_ctx_t* ctx,
                     char* err, size_t err_cap) {
    for (int i = start_idx; i < argc; i++) {
        const char* arg = argv[i];
        if (strcmp(arg, "--json") == 0 || strcmp(arg, "-j") == 0) {
            ctx->json_mode = true;
        } else if (strcmp(arg, "--human") == 0) {
            ctx->json_mode = false;
        } else if (strcmp(arg, "--raw") == 0) {
            ctx->raw_mode = true;
        } else if (strcmp(arg, "--quiet") == 0 || strcmp(arg, "-q") == 0) {
            ctx->quiet = true;
        } else if (strcmp(arg, "--force") == 0 || strcmp(arg, "-f") == 0) {
            ctx->force = true;
        } else if (strcmp(arg, "--schema") == 0) {
            ctx->schema_mode = true;
        } else if (strcmp(arg, "--all") == 0 || strcmp(arg, "-a") == 0) {
            ctx->all_mode = true;
        } else if (strcmp(arg, "--with-optional") == 0) {
            ctx->with_optional = true;
        } else if (strcmp(arg, "--stdin") == 0) {
            ctx->use_stdin = true;
        } else if (strcmp(arg, "--widget") == 0 || strcmp(arg, "--target-widget") == 0) {
            if (i + 1 >= argc) {
                snprintf(err, err_cap, "flag %s requires a value", arg);
                return false;
            }
            ctx->target_widget = argv[++i];
        } else if (strcmp(arg, "--expected-revision") == 0 || strcmp(arg, "--rev") == 0) {
            if (i + 1 >= argc) {
                snprintf(err, err_cap, "flag %s requires an integer revision", arg);
                return false;
            }
            ctx->has_expected_rev = true;
            ctx->expected_rev = strtoll(argv[++i], NULL, 10);
        } else if (strcmp(arg, "--timeout") == 0) {
            if (i + 1 >= argc) {
                snprintf(err, err_cap, "flag --timeout requires milliseconds");
                return false;
            }
            ctx->timeout_ms = (int)strtol(argv[++i], NULL, 10);
        } else if (strcmp(arg, "-p") == 0 || strcmp(arg, "--payload") == 0) {
            if (i + 1 >= argc) {
                snprintf(err, err_cap, "flag %s requires JSON string", arg);
                return false;
            }
            ctx->payload_json = argv[++i];
        } else if (strcmp(arg, "--registry") == 0) {
            if (i + 1 >= argc) {
                snprintf(err, err_cap, "flag --registry requires URL");
                return false;
            }
            ctx->registry_url = argv[++i];
        } else if (strncmp(arg, "--", 2) == 0 && arg[2] != '\0') {
            /* Dynamic action param: --key=val or --key val (or boolean --flag) */
            const char* eq = strchr(arg + 2, '=');
            if (eq) {
                char k[64];
                size_t kl = (size_t)(eq - (arg + 2));
                if (kl >= sizeof(k)) kl = sizeof(k) - 1;
                memcpy(k, arg + 2, kl);
                k[kl] = '\0';
                char qbuf[256];
                add_kv(ctx, k, strip_shell_quotes(eq + 1, qbuf, sizeof(qbuf)), false);
            } else if (i + 1 < argc && argv[i + 1][0] != '-') {
                char qbuf[256];
                add_kv(ctx, arg + 2, strip_shell_quotes(argv[++i], qbuf, sizeof(qbuf)), false);
            } else {
                add_kv(ctx, arg + 2, "true", false);
            }
        } else {
            /* Check key=value shorthand (safe in EwokOS /bin/shell without quotes!) */
            const char* eq = strchr(arg, '=');
            if (eq && eq > arg && arg[0] != '/' && strncmp(arg, "http://", 7) != 0) {
                char k[64];
                size_t kl = (size_t)(eq - arg);
                if (kl >= sizeof(k)) kl = sizeof(k) - 1;
                memcpy(k, arg, kl);
                k[kl] = '\0';
                bool valid_key = true;
                for (size_t t = 0; t < kl; t++) {
                    if (!isalnum((unsigned char)k[t]) && k[t] != '_' && k[t] != '-') {
                        valid_key = false;
                        break;
                    }
                }
                if (valid_key) {
                    char qbuf[256];
                    add_kv(ctx, k, strip_shell_quotes(eq + 1, qbuf, sizeof(qbuf)), false);
                    continue;
                }
            }
            if (ctx->npos < EWOK_MAX_POS) {
                ctx->pos[ctx->npos++] = arg;
            }
        }
    }
    return true;
}

static bool is_json_number_str(const char* s) {
    if (!s || !s[0]) return false;
    const char* p = s;
    if (*p == '-') p++;
    if (!isdigit((unsigned char)*p)) return false;
    while (isdigit((unsigned char)*p)) p++;
    if (*p == '.') {
        p++;
        if (!isdigit((unsigned char)*p)) return false;
        while (isdigit((unsigned char)*p)) p++;
    }
    return *p == '\0';
}

bool ewok_ctx_build_payload_json(const ewok_ctx_t* ctx, jbuf_t* out,
                                 char* err, size_t err_cap) {
    if (ctx->use_stdin) {
        char buf[4096];
        size_t n = fread(buf, 1, sizeof(buf) - 1, stdin);
        buf[n] = '\0';
        jval_t* v = jval_parse(buf);
        if (!v) {
            snprintf(err, err_cap, "invalid JSON on stdin");
            return false;
        }
        jval_free(v);
        jbuf_puts(out, buf);
        return true;
    }

    if (ctx->payload_json && ctx->payload_json[0]) {
        char qbuf[512];
        const char* clean = strip_shell_quotes(ctx->payload_json, qbuf, sizeof(qbuf));
        jval_t* v = jval_parse(clean);
        if (!v) {
            snprintf(err, err_cap, "invalid JSON in -p/--payload (hint: use --key val or key=val in /bin/shell)");
            return false;
        }
        jval_free(v);
        jbuf_puts(out, clean);
        return true;
    }

    jbuf_putc(out, '{');
    for (int i = 0; i < ctx->nkv; i++) {
        if (i > 0) jbuf_putc(out, ',');
        jbuf_json_str(out, ctx->kv[i].key);
        jbuf_putc(out, ':');
        const char* v = ctx->kv[i].val;
        if (!ctx->kv[i].force_str &&
            (strcmp(v, "true") == 0 || strcmp(v, "false") == 0 ||
             strcmp(v, "null") == 0 || is_json_number_str(v))) {
            jbuf_puts(out, v);
        } else {
            jbuf_json_str(out, v);
        }
    }
    jbuf_putc(out, '}');
    return true;
}

/* ---- Help & Machine-Readable --schema Generator --------------------------- */

static void emit_cmd_schema(jbuf_t* b, const ewok_cmd_t* c) {
    jbuf_putc(b, '{');
    jbuf_json_kv_str(b, "path", c->path, false);
    jbuf_json_kv_str(b, "summary", c->summary, true);
    jbuf_json_kv_str(b, "usage", c->usage, true);
    jbuf_json_kv_bool(b, "mutating", c->mutating, true);
    jbuf_puts(b, ",\"params\":[");
    for (int i = 0; i < c->nparams; i++) {
        if (i > 0) jbuf_putc(b, ',');
        jbuf_putc(b, '{');
        jbuf_json_kv_str(b, "name", c->params[i].name, false);
        jbuf_json_kv_str(b, "type", c->params[i].type, true);
        jbuf_json_kv_bool(b, "required", c->params[i].required, true);
        jbuf_json_kv_bool(b, "positional", c->params[i].positional, true);
        jbuf_json_kv_str(b, "description", c->params[i].description, true);
        jbuf_putc(b, '}');
    }
    jbuf_puts(b, "]}");
}

int cmd_help(const ewok_ctx_t* ctx) {
    char prefix[128] = {0};
    for (int i = 0; i < ctx->npos; i++) {
        size_t cur = strlen(prefix);
        snprintf(prefix + cur, sizeof(prefix) - cur, "%s%s", i ? " " : "", ctx->pos[i]);
    }
    size_t plen = strlen(prefix);

    if (ctx->schema_mode || ctx->json_mode) {
        jbuf_t jb;
        jbuf_init(&jb, 2048);
        jbuf_puts(&jb, "{\"version\":");
        jbuf_json_str(&jb, EWOK_CLI_VERSION);
        jbuf_puts(&jb, ",\"aliases\":{");
        for (int i = 0; i < EWOK_ALIAS_COUNT; i++) {
            jbuf_json_kv_str(&jb, EWOK_ALIASES[i].alias, EWOK_ALIASES[i].target, i > 0);
        }
        jbuf_puts(&jb, "},\"commands\":[");
        int n = 0;
        for (int i = 0; i < EWOK_COMMAND_COUNT; i++) {
            if (plen == 0 || strncmp(EWOK_COMMANDS[i].path, prefix, plen) == 0) {
                if (n > 0) jbuf_putc(&jb, ',');
                emit_cmd_schema(&jb, &EWOK_COMMANDS[i]);
                n++;
            }
        }
        jbuf_puts(&jb, "]}");
        if (ctx->json_mode) {
            ewok_emit_ok(ctx, jb.data, NULL);
        } else {
            fwrite(jb.data, 1, jb.len, stdout);
            fputc('\n', stdout);
        }
        jbuf_free(&jb);
        return EWOK_EXIT_OK;
    }

    printf("ewok %s — Native EwokOS CLI & npm-compatible package manager\n\n", EWOK_CLI_VERSION);
    if (plen == 0) {
        printf("Namespaces:\n");
        printf("  app | widget | service | skill   Entity lifecycle, state & control\n");
        printf("  pkg                              npm-compatible package manager\n");
        printf("  window | desktop | system        Native deskd & kernel introspection\n\n");
        printf("Top-level npm shortcuts:\n");
        printf("  ewok install|i|add <spec>        ewok uninstall|rm <pkg>\n");
        printf("  ewok update|up [pkg]             ewok search [query]\n");
        printf("  ewok info <pkg>                  ewok outdated | verify | ls\n\n");
        printf("Global flags:\n");
        printf("  --json | -j        Unified WebOS JSON envelope output\n");
        printf("  --schema           Machine-readable JSON command schema (with help)\n");
        printf("  --registry <url>   Override package registry URL\n");
        printf("  --force | -f       Override safety checks\n");
        printf("  --timeout <ms>     Override RPC / HTTP timeout\n\n");
        printf("Commands:\n");
    }
    for (int i = 0; i < EWOK_COMMAND_COUNT; i++) {
        if (plen == 0 || strncmp(EWOK_COMMANDS[i].path, prefix, plen) == 0) {
            printf("  %-22s %s\n", EWOK_COMMANDS[i].path, EWOK_COMMANDS[i].summary);
        }
    }
    return EWOK_EXIT_OK;
}

/* ---- BusyBox argv[0] + Git-style Plugin Router ---------------------------- */

static const char* base_name(const char* p) {
    if (!p) return "ewok";
    const char* s = strrchr(p, '/');
    return s ? s + 1 : p;
}

static bool is_multicall_ns(const char* name) {
    return strcmp(name, "app") == 0 || strcmp(name, "widget") == 0 ||
           strcmp(name, "service") == 0 || strcmp(name, "skill") == 0 ||
           strcmp(name, "window") == 0 || strcmp(name, "desktop") == 0 ||
           strcmp(name, "pkg") == 0 || strcmp(name, "system") == 0;
}

static int try_exec_external_plugin(const char* subcmd, int argc, char** argv, int arg_offset) {
#ifdef __ewokos__
    const char* dirs[] = { "/bin", "/usr/libexec/ewok" };
    for (size_t d = 0; d < 2; d++) {
        char path[256];
        snprintf(path, sizeof(path), "%s/ewok-%s", dirs[d], subcmd);
        if (ewok_file_exists(path)) {
            int nargs = argc - arg_offset;
            char** nargv = (char**)calloc((size_t)nargs + 2, sizeof(char*));
            if (!nargv) return -1;
            nargv[0] = path;
            for (int i = 0; i < nargs; i++) nargv[i + 1] = argv[arg_offset + i];
            nargv[nargs + 1] = NULL;
            execv(path, nargv);
            free(nargv);
            return -1;
        }
    }
#else
    (void)subcmd; (void)argc; (void)argv; (void)arg_offset;
#endif
    return -1;
}

int ewok_dispatch(int argc, char** argv) {
    /* Build normalized token stream (injecting implicit namespace if invoked as /bin/app etc.) */
    const char* prog = (argc > 0) ? base_name(argv[0]) : "ewok";
    char* norm_argv[96];
    int norm_argc = 0;

    if (is_multicall_ns(prog)) {
        norm_argv[norm_argc++] = (char*)prog;
    }
    for (int i = 1; i < argc && norm_argc < 94; i++) {
        norm_argv[norm_argc++] = argv[i];
    }

    ewok_ctx_t ctx;
    ewok_ctx_init(&ctx);

    if (norm_argc == 0 || strcmp(norm_argv[0], "-h") == 0 ||
        strcmp(norm_argv[0], "--help") == 0) {
        ctx.cmd_path = "help";
        int rc = cmd_help(&ctx);
        ewok_ctx_free(&ctx);
        return rc;
    }

    if (strcmp(norm_argv[0], "--version") == 0 || strcmp(norm_argv[0], "-V") == 0) {
        ctx.cmd_path = "version";
        jbuf_t jb;
        jbuf_init(&jb, 64);
        jbuf_printf(&jb, "{\"version\":\"%s\"}", EWOK_CLI_VERSION);
        ewok_emit_ok(&ctx, jb.data, "ewok " EWOK_CLI_VERSION);
        jbuf_free(&jb);
        ewok_ctx_free(&ctx);
        return EWOK_EXIT_OK;
    }

    /* Expand top-level npm verb aliases (e.g. `ewok install foo` -> `pkg install foo`) */
    char* expanded[96];
    int exp_argc = 0;
    bool aliased = false;
    for (int a = 0; a < EWOK_ALIAS_COUNT; a++) {
        if (strcmp(norm_argv[0], EWOK_ALIASES[a].alias) == 0) {
            static char alias_buf[64];
            snprintf(alias_buf, sizeof(alias_buf), "%s", EWOK_ALIASES[a].target);
            char* sp = strchr(alias_buf, ' ');
            if (sp) {
                *sp = '\0';
                expanded[exp_argc++] = alias_buf;
                expanded[exp_argc++] = sp + 1;
            } else {
                expanded[exp_argc++] = alias_buf;
            }
            for (int i = 1; i < norm_argc && exp_argc < 95; i++) {
                expanded[exp_argc++] = norm_argv[i];
            }
            aliased = true;
            break;
        }
    }
    char** toks = aliased ? expanded : norm_argv;
    int ntoks = aliased ? exp_argc : norm_argc;

    /* Match longest command path (2 tokens, then 1 token) */
    const ewok_cmd_t* matched = NULL;
    int consumed = 0;
    if (ntoks >= 2 && toks[0][0] != '-' && toks[1][0] != '-') {
        char two[128];
        snprintf(two, sizeof(two), "%s %s", toks[0], toks[1]);
        for (int i = 0; i < EWOK_COMMAND_COUNT; i++) {
            if (strcmp(EWOK_COMMANDS[i].path, two) == 0) {
                matched = &EWOK_COMMANDS[i];
                consumed = 2;
                break;
            }
        }
    }
    if (!matched && ntoks >= 1 && toks[0][0] != '-') {
        for (int i = 0; i < EWOK_COMMAND_COUNT; i++) {
            if (strcmp(EWOK_COMMANDS[i].path, toks[0]) == 0) {
                matched = &EWOK_COMMANDS[i];
                consumed = 1;
                break;
            }
        }
    }

    /* If user typed a known namespace alone (e.g. `ewok app` or `ewok pkg --help`), show its help */
    if (!matched && ntoks >= 1 &&
        (ntoks == 1 || strcmp(toks[1], "--help") == 0 || strcmp(toks[1], "-h") == 0 ||
         strcmp(toks[1], "--schema") == 0)) {
        bool ns_exists = false;
        size_t l = strlen(toks[0]);
        for (int i = 0; i < EWOK_COMMAND_COUNT; i++) {
            if (strncmp(EWOK_COMMANDS[i].path, toks[0], l) == 0 &&
                EWOK_COMMANDS[i].path[l] == ' ') {
                ns_exists = true;
                break;
            }
        }
        if (ns_exists) {
            ctx.cmd_path = "help";
            ctx.pos[ctx.npos++] = toks[0];
            char perr[128] = {0};
            (void)ewok_parse_args(ntoks, toks, 1, &ctx, perr, sizeof(perr));
            int rc = cmd_help(&ctx);
            ewok_ctx_free(&ctx);
            return rc;
        }
    }

    /* Git-style external plugin fallback: /bin/ewok-<subcmd> */
    if (!matched && ntoks >= 1 && toks[0][0] != '-') {
        (void)try_exec_external_plugin(toks[0], ntoks, toks, 1);
        /* Not found — emit clean structured error */
        char perr[128] = {0};
        (void)ewok_parse_args(ntoks, toks, 0, &ctx, perr, sizeof(perr));
        ctx.cmd_path = toks[0];
        char msg[192];
        snprintf(msg, sizeof(msg), "unknown command '%s' (run 'ewok help' for available commands)",
                 toks[0]);
        ewok_emit_err(&ctx, EWOK_EXIT_PARAMS, "unknown_command", msg, NULL);
        ewok_ctx_free(&ctx);
        return EWOK_EXIT_PARAMS;
    }

    if (!matched) {
        ctx.cmd_path = "help";
        int rc = cmd_help(&ctx);
        ewok_ctx_free(&ctx);
        return rc;
    }

    /* Check for trailing --help / -h on any subcommand */
    for (int i = consumed; i < ntoks; i++) {
        if (strcmp(toks[i], "--help") == 0 || strcmp(toks[i], "-h") == 0) {
            ctx.cmd_path = "help";
            ctx.pos[ctx.npos++] = matched->path;
            int rc = cmd_help(&ctx);
            ewok_ctx_free(&ctx);
            return rc;
        }
    }

    ctx.cmd_path = matched->path;
    char perr[192] = {0};
    if (!ewok_parse_args(ntoks, toks, consumed, &ctx, perr, sizeof(perr))) {
        ewok_emit_err(&ctx, EWOK_EXIT_PARAMS, "invalid_params", perr, NULL);
        ewok_ctx_free(&ctx);
        return EWOK_EXIT_PARAMS;
    }

    int rc = matched->handler(&ctx);
    ewok_ctx_free(&ctx);
    return rc;
}
