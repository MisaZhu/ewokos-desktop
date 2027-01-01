/* Linux Desk integration benchmark: identical inputs for different renderers.
 * Run inside a graphical session: sokol-window-bench /path/to/desk-sokol3d
 * The producer ACK rate measures consumption, not presentation. Read fps
 * from the renderer's status and verify the window on the desktop as well. */
#include <fcntl.h>
#include <math.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#include "desk.h"
#include "desk/client.h"
#include "sokol/sokol_scene.h"
#include "sokol_three_shm.h"

enum { WIDTH = 860, HEIGHT = 480, WARMUP = 40, SAMPLES = 180, OBJECTS = 120 };

static double now(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec + ts.tv_nsec * 1e-9;
}

static bool upload(ewok_three_shm_t* shm, unsigned id, const ssc_mesh_t* m) {
    if (m->vertex_count > EWOK_THREE_MAX_VERTS || m->index_count > EWOK_THREE_MAX_INDICES)
        return false;
    for (unsigned i = 0; i < m->vertex_count; ++i) {
        const ssc_vertex_t* v = &m->vertices[i];
        memcpy(shm->pos + 3*i, &v->pos, sizeof(v->pos));
        memcpy(shm->nrm + 3*i, &v->normal, sizeof(v->normal));
        shm->col[3*i] = v->r;
        shm->col[3*i+1] = v->g;
        shm->col[3*i+2] = v->b;
    }
    memcpy(shm->idx, m->indices, m->index_count * sizeof(*m->indices));
    shm->mesh_id = id;
    shm->vertex_count = m->vertex_count;
    shm->index_count = m->index_count;
    shm->has_colors = 1;
    uint32_t seq = shm->mesh_seq + 1;
    __atomic_store_n(&shm->mesh_seq, seq, __ATOMIC_RELEASE);
    double deadline = now() + 5;
    while (__atomic_load_n(&shm->mesh_ack, __ATOMIC_ACQUIRE) != seq) {
        if (now() > deadline) return false;
        usleep(1000);
    }
    return true;
}

static bool geometry(ewok_three_shm_t* shm) {
    ssc_mesh_t m;
    ssc_mesh_init(&m);
    bool ok = ssc_mesh_build_plane(&m, 16, 16, 32, sm_v3(.55f,.75f,.45f)) && upload(shm, 0, &m)
           && ssc_mesh_build_sphere(&m, .4f, 20, 14, sm_v3(1,.8f,.5f)) && upload(shm, 1, &m)
           && ssc_mesh_build_box(&m, .6f, .9f, .6f, 1, sm_v3(.5f,.7f,1)) && upload(shm, 2, &m);
    ssc_mesh_free(&m);
    return ok;
}

static void pose(ewok_three_frame_t* f, float t) {
    f->cam_pos[0] = 9*sinf(t*.2f);
    f->cam_pos[1] = 6;
    f->cam_pos[2] = 9*cosf(t*.2f);
    f->cam_up[1] = 1;
    f->fov_deg = 45;
    f->znear = .1f;
    f->zfar = 60;
    f->bg_top_argb = 0xff6fa8dc;
    f->bg_bottom_argb = 0xffcfe2f3;
    for (int j = 0; j < 3; ++j) {
        f->ambient_sky[j] = .45f;
        f->ambient_ground[j] = .25f;
    }
    f->lights[0] = (ewok_three_light_t){1, {.5f,1,.3f}, {1,1,1}, .9f};
    f->node_count = OBJECTS + 1;
    for (int i = 0; i <= OBJECTS; ++i) {
        ewok_three_node_t* n = &f->nodes[i];
        n->mesh_id = i ? 1+(i&1) : 0;
        n->shade = i ? SSC_SHADE_PBR_SOLID : SSC_SHADE_LAMBERT;
        n->flags = EWOK_THREE_FLAG_VERTEX_COLOR | EWOK_THREE_FLAG_LINEAR |
                   EWOK_THREE_FLAG_RECEIVE | (i ? EWOK_THREE_FLAG_CAST : 0);
        float c = i ? cosf(t+i) : 1, s = i ? sinf(t+i) : 0;
        float* m = n->matrix;
        m[0] = m[10] = c;
        m[2] = -s; m[8] = s;
        m[5] = m[15] = 1;
        if (i) {
            m[12] = ((i-1)%12 - 5.5f)*1.2f;
            m[13] = .5f + .3f*fabsf(sinf(2*t+i));
            m[14] = ((i-1)/12 - 4.5f)*1.2f;
        }
        n->albedo[0] = .9f;
        n->albedo[1] = i ? .5f+.004f*i : .9f;
        n->albedo[2] = .8f;
        n->roughness = .6f;
        n->metallic = .1f;
        n->opacity = 1;
    }
}

static void report(const char* path, const char* phase) {
    FILE* fp = fopen(path, "r");
    if (!fp) return;
    char json[2048] = {0};
    size_t len = fread(json, 1, sizeof(json)-1, fp);
    fclose(fp);
    if (!len) return;
    printf("%s", phase);
    const char* keys[] = {"\"fps\":", "\"reusedFps\":", "\"drawUs\":", "\"triangles\":", "\"backendId\":"};
    for (unsigned i = 0; i < sizeof(keys)/sizeof(*keys); ++i) {
        const char* p = strstr(json, keys[i]);
        if (p) printf(" %.*s", (int)strcspn(p, ",}"), p);
    }
    puts("");
    fflush(stdout);
}

static int compare(const void* a, const void* b) {
    double x = *(const double*)a, y = *(const double*)b;
    return (x > y) - (x < y);
}

static bool run(desk_conn_t* conn, ewok_three_shm_t* shm, const char* status, pid_t pid) {
    double intervals[SAMPLES], start = 0, still = 0, resume = 0;
    double epoch = now(), last = epoch, next_report = last + 1, idle_start = 0;
    clockid_t cpu;
    bool have_clock = clock_getcpuclockid(pid, &cpu) == 0;
    struct timespec before, after;
    for (uint32_t seq = 1;; ++seq) {
        double t = now();
        if (seq == WARMUP + 1) start = t;
        if (seq > WARMUP + 1 && !still) intervals[seq-WARMUP-2] = (t-last)*1000;
        if (seq == WARMUP + SAMPLES + 1) {
            still = t;
            qsort(intervals, SAMPLES, sizeof(double), compare);
            printf("ACK %d poses: %.2f/s median %.2f ms p95 %.2f ms\n",
                   SAMPLES, SAMPLES/(t-start), intervals[SAMPLES/2], intervals[SAMPLES*95/100-1]);
        }
        if (still && !idle_start && t-still >= 1 && have_clock && !clock_gettime(cpu, &before))
            idle_start = t;
        if (still && !resume && t-still >= 5) {
            if (idle_start && !clock_gettime(cpu, &after)) {
                double used = after.tv_sec-before.tv_sec + (after.tv_nsec-before.tv_nsec)*1e-9;
                printf("Still renderer CPU %.1f%% (100%% = one core)\n", 100*used/(t-idle_start));
            }
            resume = t;
        }
        if (resume && t-resume >= 3) return true;
        if (t >= next_report) {
            report(status, resume ? "resume" : still ? "still" : "moving");
            next_report = t + 1;
        }
        last = t;
        ewok_three_frame_t* f = &shm->frames[seq&1];
        pose(f, !still ? seq/40.f : 5.5f + (resume ? (float)(t-resume) : 0));
        f->time_sec = (float)(t-epoch);
        __atomic_store_n(&shm->frame_seq, seq, __ATOMIC_RELEASE);
        while (__atomic_load_n(&shm->frame_ack, __ATOMIC_ACQUIRE) != seq) {
            if (now()-t > 5) return false;
            desk_event_t ev;
            while (desk_wait_event(conn, &ev, 0) > 0) {}
            usleep(1000);
        }
    }
}

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    desk_conn_t* conn = desk_connect(DESK_DEV_PATH);
    desk_surface_t surf = {0};
    desk_win_configure_t cf = {0};
    if (!conn || desk_surface_create(conn, WIDTH, HEIGHT, DESK_SURFACE_FLAG_OPAQUE, &surf) ||
        desk_win_create(conn, &surf, DESK_WIN_TYPE_NORMAL, DESK_WIN_FLAG_DECORATED,
                        20, 10, "Sokol benchmark", "sokol.bench", &cf) ||
        desk_win_show(conn, cf.win_id, true)) return 1;
    /* Committing before binding the window leaves it pending its opening animation. */
    for (unsigned i = 0; i < WIDTH*HEIGHT; ++i) ((uint32_t*)surf.pixels)[i] = 0xff202020;
    if (desk_surface_commit(conn, &surf, NULL, 0)) return 1;

    int id = getpid();
    char path[96], cmd[96], status[96], ctl[32], win[16], w[16], h[16];
    snprintf(path, sizeof(path), "/tmp/desk-sub-three-%d.shm", id);
    snprintf(ctl, sizeof(ctl), "bench%d", id);
    snprintf(cmd, sizeof(cmd), "/tmp/desk-sub-%s.cmd", ctl);
    snprintf(status, sizeof(status), "/tmp/desk-sub-%s.json", ctl);
    snprintf(win, sizeof(win), "%d", cf.win_id);
    snprintf(w, sizeof(w), "%d", WIDTH);
    snprintf(h, sizeof(h), "%d", HEIGHT);
    int fd = open(path, O_RDWR | O_CREAT | O_EXCL, 0600);
    if (fd < 0) return 1;
    bool ok = false;
    pid_t pid = -1;
    if (ftruncate(fd, EWOK_THREE_SHM_SIZE)) goto done;
    ewok_three_shm_t* shm = mmap(NULL, EWOK_THREE_SHM_SIZE, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (shm == MAP_FAILED) goto done;
    shm->magic = EWOK_THREE_SHM_MAGIC;
    FILE* fp = fopen(cmd, "wx");
    if (!fp) goto done;
    fprintf(fp, "three_shm %d\n", id);
    if (fclose(fp)) goto done;
    pid = fork();
    if (pid == 0) {
        execl(argv[1], argv[1], win, ctl, "0", "0", w, h, "auto", NULL);
        _exit(127);
    }
    if (pid > 0) ok = geometry(shm) && run(conn, shm, status, pid);
    if (pid > 0) {
        kill(pid, SIGTERM);
        waitpid(pid, NULL, 0);
    }
    munmap(shm, EWOK_THREE_SHM_SIZE);
    unlink(cmd);
    unlink(status);
done:
    close(fd);
    unlink(path);
    desk_win_destroy(conn, cf.win_id);
    desk_surface_destroy(conn, &surf);
    desk_disconnect(conn);
    if (!ok) fprintf(stderr, "Sokol window benchmark failed (renderer or bridge unavailable)\n");
    return ok ? 0 : 1;
}
