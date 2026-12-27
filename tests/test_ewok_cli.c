/* test_ewok_cli.c — Host C unit test suite for /bin/ewok core modules:
 *   1. jdom RFC-8259 JSON parser & raw slicing
 *   2. FIPS 180-4 SHA-256 + Base64 SRI integrity verification
 *   3. Local /apps registry scan & dependency graph validation (widget->app ban + cycles)
 *   4. Cross-process /tmp/nsh-ctrl/ snapshot flattening (recursive hosted[]) & ambiguity
 *   5. Streaming zlib gzip + POSIX ustar .tgz extraction & path-traversal rejection
 *   6. /bin/shell-safe argument parser & payload builder + BusyBox argv[0] dispatch
 */
#include "ewok.h"
#include "jdom.h"

#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <zlib.h>

static int g_passed = 0;
#define RUN_TEST(fn) do { fn(); g_passed++; printf("  [PASS] %s\n", #fn); } while (0)

static void test_jdom_and_raw_slice(void) {
    const char* src =
        "{\"name\":\"@ewok/clock\",\"version\":\"1.0.0\",\"count\":42,\"ok\":true,"
        "\"state\":{\"city\":\"\\u4e1c\\u4eac\",\"offset\":9},"
        "\"hosted\":[{\"instanceId\":\"p1:w1\",\"entityId\":\"os.widget.Weather\"}]}";
    jval_t* v = jval_parse(src);
    assert(v != NULL);
    assert(strcmp(jval_str(v, "name", ""), "@ewok/clock") == 0);
    assert(jval_int(v, "count", 0) == 42);
    assert(jval_bool(v, "ok", false) == true);

    const jval_t* st = jval_get(v, "state");
    assert(st != NULL && st->type == JVAL_OBJECT);
    assert(strcmp(jval_str(st, "city", ""), "东京") == 0);
    assert(st->raw != NULL && st->raw[0] == '{' && st->raw[st->raw_len - 1] == '}');

    const jval_t* h = jval_get(v, "hosted");
    assert(jval_arr_len(h) == 1);
    assert(strcmp(jval_str(jval_arr_get(h, 0), "entityId", ""), "os.widget.Weather") == 0);
    jval_free(v);
}

static void test_sha256_and_sri(void) {
    /* Standard NIST test vector: SHA-256("abc") */
    char hex[65];
    ewok_sha256_hex((const uint8_t*)"abc", 3, hex);
    assert(strcmp(hex, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad") == 0);

    char sri[80];
    ewok_sha256_sri((const uint8_t*)"abc", 3, sri, sizeof(sri));
    assert(strncmp(sri, "sha256-", 7) == 0);
    assert(ewok_verify_integrity((const uint8_t*)"abc", 3, sri) == true);
    assert(ewok_verify_integrity((const uint8_t*)"abd", 3, sri) == false);
}

static void test_registry_and_graph_validation(void) {
    char root[128];
    snprintf(root, sizeof(root), "/tmp/test_ewok_reg_%d", (int)getpid());
    (void)ewok_rm_rf(root);
    assert(ewok_mkdir_p(root, 0755));

    char d1[192], d2[192], p1[256], p2[256];
    snprintf(d1, sizeof(d1), "%s/weather", root);
    snprintf(d2, sizeof(d2), "%s/hello", root);
    assert(ewok_mkdir_p(d1, 0755));
    assert(ewok_mkdir_p(d2, 0755));

    snprintf(p1, sizeof(p1), "%s/package.json", d1);
    const char* w_pkg =
        "{\"name\":\"@ewok/weather\",\"version\":\"1.0.0\",\"entities\":["
        "{\"id\":\"os.widget.Weather\",\"type\":\"widget\",\"shortId\":\"weather\",\"standalone\":true,\"name\":\"Weather\"}"
        "]}";
    assert(ewok_write_file(p1, w_pkg, strlen(w_pkg)));

    snprintf(p2, sizeof(p2), "%s/package.json", d2);
    const char* h_pkg =
        "{\"name\":\"@ewok/hello\",\"version\":\"1.0.0\",\"entities\":["
        "{\"id\":\"os.app.Hello\",\"type\":\"app\",\"shortId\":\"hello\",\"name\":\"Hello\",\"dependsOn\":[\"os.widget.Weather\"]}"
        "]}";
    assert(ewok_write_file(p2, h_pkg, strlen(h_pkg)));

    ewok_registry_t reg;
    ewok_registry_init(&reg);
    assert(ewok_registry_scan(&reg, root));
    assert(reg.pkg_count == 2);
    assert(reg.count == 2);
    assert(ewok_registry_find(&reg, "weather", "widget") != NULL);
    assert(ewok_registry_find(&reg, "os.app.Hello", "app") != NULL);

    char err[256] = {0};
    assert(ewok_registry_validate_graph(&reg, err, sizeof(err)) == true);
    /* Reverse dependency check: weather cannot be removed while hello requires it */
    assert(ewok_registry_check_reverse_deps(&reg, "weather", err, sizeof(err)) == false);
    assert(strstr(err, "os.app.Hello") != NULL);

    /* Now introduce forbidden widget -> app dependency and confirm rejection */
    const char* bad_pkg =
        "{\"name\":\"@ewok/weather\",\"version\":\"1.0.0\",\"entities\":["
        "{\"id\":\"os.widget.Weather\",\"type\":\"widget\",\"name\":\"Weather\",\"dependsOn\":[\"os.app.Hello\"]}"
        "]}";
    assert(ewok_write_file(p1, bad_pkg, strlen(bad_pkg)));
    ewok_registry_free(&reg);
    ewok_registry_init(&reg);
    assert(ewok_registry_scan(&reg, root));
    err[0] = '\0';
    assert(ewok_registry_validate_graph(&reg, err, sizeof(err)) == false);
    assert(strstr(err, "forbidden dependency") != NULL);

    ewok_registry_free(&reg);
    (void)ewok_rm_rf(root);
}

static void test_ctrl_ipc_hosted_and_ambiguity(void) {
    char cdir[128];
    snprintf(cdir, sizeof(cdir), "/tmp/test_ewok_ctrl_%d", (int)getpid());
    (void)ewok_rm_rf(cdir);
    assert(ewok_mkdir_p(cdir, 0755));

    int pid = (int)getpid();
    char spath[256];
    snprintf(spath, sizeof(spath), "%s/state.%d.json", cdir, pid);
    char snap[1024];
    snprintf(snap, sizeof(snap),
        "{\"pid\":%d,\"winId\":7,\"root\":"
        "{\"instanceId\":\"p%d:hello-1\",\"entityId\":\"os.app.Hello\",\"entityType\":\"app\",\"revision\":3,"
        "\"state\":{\"count\":5},\"hosted\":["
        "{\"instanceId\":\"p%d:w-1\",\"entityId\":\"os.widget.Weather\",\"entityType\":\"widget\",\"region\":\"weather\",\"revision\":2,\"state\":{\"city\":\"北京\"}},"
        "{\"instanceId\":\"p%d:w-2\",\"entityId\":\"os.widget.Weather\",\"entityType\":\"widget\",\"region\":\"alt\",\"revision\":1,\"state\":{\"city\":\"上海\"}}"
        "]}}", pid, pid, pid, pid);
    assert(ewok_write_file(spath, snap, strlen(snap)));

    int cnt = 0;
    char* all = ewok_ctrl_list_instances_json(cdir, NULL, NULL, &cnt);
    assert(cnt == 3);
    free(all);

    /* Querying Weather without exact instanceId must return EWOK_EXIT_AMBIGUOUS + candidates */
    char* st_json = NULL;
    char* meta_json = NULL;
    char ec[48] = {0}, em[256] = {0};
    int rc = ewok_ctrl_get_state_json(cdir, "os.widget.Weather", "widget",
                                      &st_json, ec, sizeof(ec), em, sizeof(em), &meta_json);
    assert(rc == EWOK_EXIT_AMBIGUOUS);
    assert(strcmp(ec, "ambiguous_target") == 0);
    assert(meta_json != NULL && strstr(meta_json, "candidates") != NULL);
    free(meta_json);

    /* Exact instanceId resolves unambiguously */
    char exact[64];
    snprintf(exact, sizeof(exact), "p%d:w-1", pid);
    rc = ewok_ctrl_get_state_json(cdir, exact, "widget",
                                  &st_json, ec, sizeof(ec), em, sizeof(em), &meta_json);
    assert(rc == EWOK_EXIT_OK);
    assert(st_json != NULL && strstr(st_json, "北京") != NULL);
    free(st_json);
    free(meta_json);
    (void)ewok_rm_rf(cdir);
}

static void build_ustar_entry(uint8_t* out, const char* name, const char* content) {
    memset(out, 0, 1024);
    size_t clen = strlen(content);
    snprintf((char*)out, 100, "%s", name);
    snprintf((char*)(out + 100), 8, "%07o", 0644);
    snprintf((char*)(out + 108), 8, "%07o", 0);
    snprintf((char*)(out + 116), 8, "%07o", 0);
    snprintf((char*)(out + 124), 12, "%011lo", (unsigned long)clen);
    snprintf((char*)(out + 136), 12, "%011o", 0);
    memset(out + 148, ' ', 8);
    out[156] = '0';
    memcpy(out + 257, "ustar", 6);
    memcpy(out + 263, "00", 2);
    unsigned sum = 0;
    for (int i = 0; i < 512; i++) sum += out[i];
    snprintf((char*)(out + 148), 7, "%06o", sum);
    out[154] = '\0';
    out[155] = ' ';
    memcpy(out + 512, content, clen);
}

static void test_tgz_extract_and_traversal_guard(void) {
    /* Create valid gzipped ustar with package/package.json */
    uint8_t tar[2048];
    memset(tar, 0, sizeof(tar));
    const char* body = "{\"name\":\"@ewok/demo\",\"version\":\"1.0.0\"}";
    build_ustar_entry(tar, "package/package.json", body);

    z_stream zs;
    memset(&zs, 0, sizeof(zs));
    assert(deflateInit2(&zs, Z_DEFAULT_COMPRESSION, Z_DEFLATED, 16 + MAX_WBITS, 8, Z_DEFAULT_STRATEGY) == Z_OK);
    uint8_t gz[2048];
    zs.next_in = tar;
    zs.avail_in = sizeof(tar);
    zs.next_out = gz;
    zs.avail_out = sizeof(gz);
    assert(deflate(&zs, Z_FINISH) == Z_STREAM_END);
    size_t gz_len = sizeof(gz) - zs.avail_out;
    deflateEnd(&zs);

    char dest[128];
    snprintf(dest, sizeof(dest), "/tmp/test_ewok_tgz_%d", (int)getpid());
    (void)ewok_rm_rf(dest);
    char err[192] = {0};
    assert(ewok_extract_tgz_mem(gz, gz_len, dest, true, err, sizeof(err)) == true);

    char pjson[192];
    snprintf(pjson, sizeof(pjson), "%s/package.json", dest);
    char* got = ewok_read_file(pjson, NULL);
    assert(got != NULL && strcmp(got, body) == 0);
    free(got);
    (void)ewok_rm_rf(dest);

    /* Now verify path traversal (`package/../evil.txt`) is rejected! */
    uint8_t bad_tar[2048];
    memset(bad_tar, 0, sizeof(bad_tar));
    build_ustar_entry(bad_tar, "package/../evil.txt", "pwn");
    err[0] = '\0';
    assert(ewok_extract_tgz_mem(bad_tar, sizeof(bad_tar), dest, true, err, sizeof(err)) == false);
    assert(strstr(err, "unsafe path") != NULL);
    (void)ewok_rm_rf(dest);
}

static void test_shell_safe_arg_parser(void) {
    char* argv[] = {
        "ewok", "widget", "control", "os.widget.Clock", "setCity",
        "--city", "'东京'", "offset=9", "--enabled", "--json", "--expected-revision", "4"
    };
    ewok_ctx_t ctx;
    ewok_ctx_init(&ctx);
    char err[128] = {0};
    assert(ewok_parse_args(12, argv, 3, &ctx, err, sizeof(err)) == true);
    assert(ctx.json_mode == true);
    assert(ctx.has_expected_rev == true && ctx.expected_rev == 4);
    assert(ctx.npos == 2);
    assert(strcmp(ctx.pos[0], "os.widget.Clock") == 0);
    assert(strcmp(ctx.pos[1], "setCity") == 0);

    jbuf_t payload;
    jbuf_init(&payload, 128);
    assert(ewok_ctx_build_payload_json(&ctx, &payload, err, sizeof(err)) == true);
    jval_t* pv = jval_parse(payload.data);
    assert(pv != NULL);
    assert(strcmp(jval_str(pv, "city", ""), "东京") == 0);
    assert(jval_int(pv, "offset", 0) == 9);
    assert(jval_bool(pv, "enabled", false) == true);
    jval_free(pv);
    jbuf_free(&payload);
    ewok_ctx_free(&ctx);
}

static void test_fractal_standalone_and_nested_registry(void) {
    char root[] = "/tmp/ewok_cli_fractal_XXXXXX";
    assert(mkdtemp(root) != NULL);

    char p[512];
    /* 1. Pure standalone app with ZERO service/widget/skill */
    snprintf(p, sizeof(p), "%s/notes", root);
    assert(ewok_mkdir_p(p, 0755));
    snprintf(p, sizeof(p), "%s/notes/package.json", root);
    const char* notes_pkg =
        "{\"name\":\"@ewok/notes\",\"version\":\"1.0.0\",\"entities\":["
        "{\"id\":\"os.app.Notes\",\"type\":\"app\",\"shortId\":\"notes\",\"entry\":\"App.tsx\"}"
        "]}";
    assert(ewok_write_file(p, notes_pkg, strlen(notes_pkg)));

    /* 2. Top-level standalone service & skill */
    snprintf(p, sizeof(p), "%s/clock-service", root);
    assert(ewok_mkdir_p(p, 0755));
    snprintf(p, sizeof(p), "%s/clock-service/package.json", root);
    const char* clock_svc =
        "{\"name\":\"@ewok/clock-service\",\"version\":\"1.0.0\",\"entities\":["
        "{\"id\":\"os.service.Clock\",\"type\":\"service\",\"entry\":\"clockService.ts\"}"
        "]}";
    assert(ewok_write_file(p, clock_svc, strlen(clock_svc)));

    snprintf(p, sizeof(p), "%s/ops-skill", root);
    assert(ewok_mkdir_p(p, 0755));
    snprintf(p, sizeof(p), "%s/ops-skill/package.json", root);
    const char* ops_skill =
        "{\"name\":\"@ewok/ops-skill\",\"version\":\"1.0.0\",\"entities\":["
        "{\"id\":\"os.skill.Ops\",\"type\":\"skill\",\"entry\":\"SKILL.md\"}"
        "]}";
    assert(ewok_write_file(p, ops_skill, strlen(ops_skill)));

    /* 3. App cluster containing nested xx-service, xx-widget, xx-skill */
    snprintf(p, sizeof(p), "%s/radio/radio-service", root);
    assert(ewok_mkdir_p(p, 0755));
    snprintf(p, sizeof(p), "%s/radio/radio-widget", root);
    assert(ewok_mkdir_p(p, 0755));
    snprintf(p, sizeof(p), "%s/radio/radio-skill", root);
    assert(ewok_mkdir_p(p, 0755));

    snprintf(p, sizeof(p), "%s/radio/package.json", root);
    const char* radio_app =
        "{\"name\":\"@ewok/radio\",\"version\":\"1.0.0\",\"entities\":["
        "{\"id\":\"os.app.Radio\",\"type\":\"app\",\"shortId\":\"radio\",\"entry\":\"App.tsx\","
        "\"dependsOn\":[\"os.widget.Radio\",\"os.service.Radio\",\"os.service.Clock\"]}"
        "]}";
    assert(ewok_write_file(p, radio_app, strlen(radio_app)));

    snprintf(p, sizeof(p), "%s/radio/radio-service/package.json", root);
    const char* radio_svc =
        "{\"name\":\"@ewok/radio-service\",\"version\":\"1.0.0\",\"entities\":["
        "{\"id\":\"os.service.Radio\",\"type\":\"service\",\"entry\":\"radioService.ts\"}"
        "]}";
    assert(ewok_write_file(p, radio_svc, strlen(radio_svc)));

    snprintf(p, sizeof(p), "%s/radio/radio-widget/package.json", root);
    const char* radio_wgt =
        "{\"name\":\"@ewok/radio-widget\",\"version\":\"1.0.0\",\"entities\":["
        "{\"id\":\"os.widget.Radio\",\"type\":\"widget\",\"entry\":\"RadioWidget.tsx\","
        "\"dependsOn\":[\"os.service.Radio\"]}"
        "]}";
    assert(ewok_write_file(p, radio_wgt, strlen(radio_wgt)));

    snprintf(p, sizeof(p), "%s/radio/radio-skill/package.json", root);
    const char* radio_sk =
        "{\"name\":\"@ewok/radio-skill\",\"version\":\"1.0.0\",\"entities\":["
        "{\"id\":\"os.skill.Radio\",\"type\":\"skill\",\"entry\":\"SKILL.md\"}"
        "]}";
    assert(ewok_write_file(p, radio_sk, strlen(radio_sk)));

    ewok_registry_t reg;
    ewok_registry_init(&reg);
    assert(ewok_registry_scan(&reg, root));
    assert(reg.pkg_count == 7);
    assert(reg.count == 7);

    char err[256] = {0};
    assert(ewok_registry_validate_graph(&reg, err, sizeof(err)));
    assert(ewok_registry_find(&reg, "os.app.Notes", "app") != NULL);
    assert(ewok_registry_find(&reg, "os.service.Clock", "service") != NULL);
    assert(ewok_registry_find(&reg, "os.skill.Ops", "skill") != NULL);
    assert(ewok_registry_find(&reg, "os.widget.Radio", "widget") != NULL);
    assert(ewok_registry_find(&reg, "os.service.Radio", "service") != NULL);
    assert(ewok_registry_find(&reg, "os.skill.Radio", "skill") != NULL);

    /* Uninstalling whole cluster `radio` should NOT be blocked by its own nested entities */
    assert(ewok_registry_check_reverse_deps(&reg, "radio", err, sizeof(err)));
    /* Uninstalling standalone `clock-service` MUST be blocked because `radio` depends on it */
    assert(!ewok_registry_check_reverse_deps(&reg, "clock-service", err, sizeof(err)));

    ewok_registry_free(&reg);
    ewok_rm_rf(root);
}

static void test_binding_json_validation(void) {
    char root[256];
    snprintf(root, sizeof(root), "/tmp/ewok_cli_bindings_%d", (int)getpid());
    ewok_rm_rf(root);
    assert(ewok_mkdir_p(root, 0755));

    char pkg[320], p[384];
    snprintf(pkg, sizeof(pkg), "%s/demo", root);
    assert(ewok_mkdir_p(pkg, 0755));
    snprintf(p, sizeof(p), "%s/package.json", pkg);
    const char* s_pkg = "{\"name\":\"@ewok/demo\",\"version\":\"1.0.0\",\"entities\":[{\"id\":\"os.app.Demo\",\"type\":\"app\",\"entry\":\"Demo.tsx\"}]}";
    assert(ewok_write_file(p, s_pkg, strlen(s_pkg)));

    /* 1) Valid implicit binding.json passes */
    snprintf(p, sizeof(p), "%s/binding.json", pkg);
    const char* s_ok = "{\"version\":1,\"bindings\":[{\"id\":\"r1\",\"from\":\"weather.state.city\",\"to\":\"clock.control.setCity\",\"param\":\"city\"}]}";
    assert(ewok_write_file(p, s_ok, strlen(s_ok)));
    ewok_registry_t reg;
    ewok_registry_init(&reg);
    assert(ewok_registry_scan(&reg, root));
    char err[256] = {0};
    assert(ewok_registry_validate_graph(&reg, err, sizeof(err)));
    ewok_registry_free(&reg);

    /* 2) Invalid endpoint syntax rejected */
    const char* s_bad = "{\"bindings\":[{\"from\":\"bad_no_state\",\"to\":\"clock.control.setCity\"}]}";
    assert(ewok_write_file(p, s_bad, strlen(s_bad)));
    ewok_registry_init(&reg);
    assert(ewok_registry_scan(&reg, root));
    assert(!ewok_registry_validate_graph(&reg, err, sizeof(err)));
    assert(strstr(err, "invalid") != NULL);
    ewok_registry_free(&reg);

    /* 3) Ambiguous binding.json + bindings.json rejected */
    const char* s_arr = "[{\"from\":\"a.state.x\",\"to\":\"b.control.y\"}]";
    assert(ewok_write_file(p, s_arr, strlen(s_arr)));
    char p2[384];
    snprintf(p2, sizeof(p2), "%s/bindings.json", pkg);
    assert(ewok_write_file(p2, s_arr, strlen(s_arr)));
    ewok_registry_init(&reg);
    assert(ewok_registry_scan(&reg, root));
    assert(!ewok_registry_validate_graph(&reg, err, sizeof(err)));
    assert(strstr(err, "both binding.json and bindings.json") != NULL);
    ewok_registry_free(&reg);
    unlink(p2);

    /* 4) Unsafe traversal in explicit entity.bindings rejected */
    snprintf(p, sizeof(p), "%s/package.json", pkg);
    const char* s_esc = "{\"name\":\"@ewok/demo\",\"version\":\"1.0.0\",\"entities\":[{\"id\":\"os.app.Demo\",\"type\":\"app\",\"entry\":\"Demo.tsx\",\"bindings\":\"../escape.json\"}]}";
    assert(ewok_write_file(p, s_esc, strlen(s_esc)));
    ewok_registry_init(&reg);
    assert(ewok_registry_scan(&reg, root));
    assert(!ewok_registry_validate_graph(&reg, err, sizeof(err)));
    assert(strstr(err, "unsafe bindings path") != NULL);
    ewok_registry_free(&reg);

    ewok_rm_rf(root);
}

int main(void) {
    printf("Running test_ewok_cli...\n");
    RUN_TEST(test_jdom_and_raw_slice);
    RUN_TEST(test_sha256_and_sri);
    RUN_TEST(test_registry_and_graph_validation);
    RUN_TEST(test_fractal_standalone_and_nested_registry);
    RUN_TEST(test_binding_json_validation);
    RUN_TEST(test_ctrl_ipc_hosted_and_ambiguity);
    RUN_TEST(test_tgz_extract_and_traversal_guard);
    RUN_TEST(test_shell_safe_arg_parser);
    printf("test_ewok_cli: all %d tests passed!\n", g_passed);
    return 0;
}
