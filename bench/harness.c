/*
 * Tiny spawn harness for omnifetch / microfetch timings.
 *
 * Why this exists: `--timing` starts its clock after process bring-up and
 * adds Instant::now() around every module; hyperfine still sits in its own
 * process and reports a mean that moves with outliers. This program is a
 * small C parent: pin one CPU, posix_spawn the target with stdout/stderr
 * on /dev/null, wait4, CLOCK_MONOTONIC_RAW. It prints min / median / p90
 * of wall time and of the child's user+sys rusage.
 *
 * Build:
 *   clang -O2 -Wall -Wextra -o bench/harness bench/harness.c
 *   gcc   -O2 -Wall -Wextra -o bench/harness bench/harness.c
 *
 * Run:
 *   bench/harness --warmup 50 --runs 200 -- \
 *     target/.../omnifetch --logo none -- \
 *     /tmp/omnifetch-orig --logo none
 *
 *   bench/harness --check -- \
 *     opt/omnifetch --logo none -- \
 *     orig/omnifetch --logo none
 */

#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <sched.h>
#include <spawn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

extern char **environ;

enum { MAX_CMDS = 16, MAX_ARGS = 64, MAX_SAMPLES = 10000, OUT_CAP = 1 << 20 };

typedef struct {
    char *argv[MAX_ARGS];
    int argc;
} Cmd;

typedef struct {
    uint64_t wall_ns;
    uint64_t cpu_ns;
} Sample;

static void die(const char *msg) {
    perror(msg);
    exit(1);
}

static uint64_t now_ns(void) {
    struct timespec ts;
#ifdef CLOCK_MONOTONIC_RAW
    clockid_t clk = CLOCK_MONOTONIC_RAW;
#else
    clockid_t clk = CLOCK_MONOTONIC;
#endif
    if (clock_gettime(clk, &ts) != 0) {
        die("clock_gettime");
    }
    return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}

static uint64_t tv_ns(const struct timeval *tv) {
    return (uint64_t)tv->tv_sec * 1000000000ull + (uint64_t)tv->tv_usec * 1000ull;
}

static int cmp_u64(const void *a, const void *b) {
    uint64_t x = *(const uint64_t *)a;
    uint64_t y = *(const uint64_t *)b;
    return (x > y) - (x < y);
}

static uint64_t percentile(uint64_t *sorted, int n, int pct) {
    if (n <= 0) {
        return 0;
    }
    int idx = (int)((pct / 100.0) * (n - 1) + 0.5);
    if (idx < 0) {
        idx = 0;
    }
    if (idx >= n) {
        idx = n - 1;
    }
    return sorted[idx];
}

static void pin_cpu(int cpu) {
    cpu_set_t set;
    if (cpu < 0) {
        return;
    }
    CPU_ZERO(&set);
    CPU_SET(cpu, &set);
    if (sched_setaffinity(0, sizeof(set), &set) != 0) {
        fprintf(stderr, "harness: sched_setaffinity(%d): %s\n", cpu, strerror(errno));
    }
}

static int spawn_wait(char *const argv[], int nullfd, Sample *out, int capture, char *buf, size_t cap,
                      size_t *got) {
    posix_spawn_file_actions_t fa;
    posix_spawnattr_t attr;
    pid_t pid;
    int pipefd[2] = {-1, -1};
    int status;
    struct rusage ru;

    if (posix_spawn_file_actions_init(&fa) != 0) {
        die("posix_spawn_file_actions_init");
    }
    if (posix_spawnattr_init(&attr) != 0) {
        die("posix_spawnattr_init");
    }

    if (capture) {
        if (pipe(pipefd) != 0) {
            die("pipe");
        }
        posix_spawn_file_actions_adddup2(&fa, pipefd[1], STDOUT_FILENO);
        posix_spawn_file_actions_adddup2(&fa, nullfd, STDERR_FILENO);
        posix_spawn_file_actions_addclose(&fa, pipefd[0]);
        posix_spawn_file_actions_addclose(&fa, pipefd[1]);
    } else {
        posix_spawn_file_actions_adddup2(&fa, nullfd, STDOUT_FILENO);
        posix_spawn_file_actions_adddup2(&fa, nullfd, STDERR_FILENO);
    }

    uint64_t t0 = now_ns();
    /* posix_spawn keeps a relative path relative to cwd; posix_spawnp
     * would search PATH and miss ./target/... binaries. */
    int rc = strchr(argv[0], '/') ? posix_spawn(&pid, argv[0], &fa, &attr, argv, environ)
                                  : posix_spawnp(&pid, argv[0], &fa, &attr, argv, environ);
    posix_spawn_file_actions_destroy(&fa);
    posix_spawnattr_destroy(&attr);
    if (rc != 0) {
        fprintf(stderr, "harness: posix_spawnp(%s): %s\n", argv[0], strerror(rc));
        if (capture) {
            close(pipefd[0]);
            close(pipefd[1]);
        }
        return -1;
    }
    if (capture) {
        close(pipefd[1]);
        size_t n = 0;
        while (n < cap) {
            ssize_t r = read(pipefd[0], buf + n, cap - n);
            if (r < 0) {
                if (errno == EINTR) {
                    continue;
                }
                die("read");
            }
            if (r == 0) {
                break;
            }
            n += (size_t)r;
        }
        close(pipefd[0]);
        *got = n;
    }

    if (wait4(pid, &status, 0, &ru) < 0) {
        die("wait4");
    }
    uint64_t t1 = now_ns();
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) {
        fprintf(stderr, "harness: %s exited abnormally (status %d)\n", argv[0], status);
        return -1;
    }
    if (out) {
        out->wall_ns = t1 - t0;
        out->cpu_ns = tv_ns(&ru.ru_utime) + tv_ns(&ru.ru_stime);
    }
    return 0;
}

static void print_us(const char *label, uint64_t ns) {
    printf("%s %7.1f us", label, ns / 1000.0);
}

static void bench_cmd(const Cmd *cmd, int warmup, int runs, int nullfd) {
    Sample samples[MAX_SAMPLES];
    uint64_t walls[MAX_SAMPLES];
    uint64_t cpus[MAX_SAMPLES];
    int i;

    if (runs > MAX_SAMPLES) {
        fprintf(stderr, "harness: --runs max is %d\n", MAX_SAMPLES);
        exit(1);
    }

    for (i = 0; i < warmup; i++) {
        if (spawn_wait(cmd->argv, nullfd, NULL, 0, NULL, 0, NULL) != 0) {
            exit(1);
        }
    }
    for (i = 0; i < runs; i++) {
        if (spawn_wait(cmd->argv, nullfd, &samples[i], 0, NULL, 0, NULL) != 0) {
            exit(1);
        }
        walls[i] = samples[i].wall_ns;
        cpus[i] = samples[i].cpu_ns;
    }
    qsort(walls, (size_t)runs, sizeof(uint64_t), cmp_u64);
    qsort(cpus, (size_t)runs, sizeof(uint64_t), cmp_u64);

    printf("%s", cmd->argv[0]);
    for (i = 1; i < cmd->argc; i++) {
        printf(" %s", cmd->argv[i]);
    }
    printf("\n  wall ");
    print_us("min", walls[0]);
    print_us("  med", percentile(walls, runs, 50));
    print_us("  p90", percentile(walls, runs, 90));
    printf("\n  cpu  ");
    print_us("min", cpus[0]);
    print_us("  med", percentile(cpus, runs, 50));
    print_us("  p90", percentile(cpus, runs, 90));
    printf("\n");
}

static int check_cmds(const Cmd *cmds, int ncmds, int nullfd) {
    char *bufs[MAX_CMDS];
    size_t lens[MAX_CMDS];
    int i;
    int ok = 1;

    for (i = 0; i < ncmds; i++) {
        bufs[i] = malloc(OUT_CAP);
        if (!bufs[i]) {
            die("malloc");
        }
        if (spawn_wait(cmds[i].argv, nullfd, NULL, 1, bufs[i], OUT_CAP, &lens[i]) != 0) {
            exit(1);
        }
        if (lens[i] == OUT_CAP) {
            fprintf(stderr, "harness: output of %s exceeded %d bytes\n", cmds[i].argv[0], OUT_CAP);
            exit(1);
        }
    }
    for (i = 1; i < ncmds; i++) {
        if (lens[i] != lens[0] || memcmp(bufs[i], bufs[0], lens[0]) != 0) {
            fprintf(stderr, "harness: stdout mismatch: %s vs %s (%zu vs %zu bytes)\n",
                    cmds[0].argv[0], cmds[i].argv[0], lens[0], lens[i]);
            ok = 0;
        }
    }
    if (ok) {
        printf("stdout match: %d commands, %zu bytes\n", ncmds, lens[0]);
    }
    for (i = 0; i < ncmds; i++) {
        free(bufs[i]);
    }
    return ok ? 0 : 1;
}

static void usage(void) {
    fprintf(stderr,
            "usage: harness [--warmup N] [--runs N] [--cpu N] [--check] -- cmd [args...] [-- cmd "
            "[args...] ...]\n");
    exit(2);
}

int main(int argc, char **argv) {
    int warmup = 40;
    int runs = 150;
    int cpu = 0;
    int check = 0;
    int i = 1;
    Cmd cmds[MAX_CMDS];
    int ncmds = 0;
    int nullfd;

    while (i < argc) {
        if (strcmp(argv[i], "--warmup") == 0 && i + 1 < argc) {
            warmup = atoi(argv[++i]);
        } else if (strcmp(argv[i], "--runs") == 0 && i + 1 < argc) {
            runs = atoi(argv[++i]);
        } else if (strcmp(argv[i], "--cpu") == 0 && i + 1 < argc) {
            cpu = atoi(argv[++i]);
        } else if (strcmp(argv[i], "--check") == 0) {
            check = 1;
        } else if (strcmp(argv[i], "--") == 0) {
            i++;
            break;
        } else if (strcmp(argv[i], "-h") == 0 || strcmp(argv[i], "--help") == 0) {
            usage();
        } else {
            usage();
        }
        i++;
    }
    if (i >= argc || warmup < 0 || runs <= 0) {
        usage();
    }

    while (i < argc && ncmds < MAX_CMDS) {
        Cmd *c = &cmds[ncmds];
        c->argc = 0;
        while (i < argc && strcmp(argv[i], "--") != 0) {
            if (c->argc + 1 >= MAX_ARGS) {
                fprintf(stderr, "harness: too many args\n");
                return 2;
            }
            c->argv[c->argc++] = argv[i++];
        }
        c->argv[c->argc] = NULL;
        if (c->argc == 0) {
            usage();
        }
        ncmds++;
        if (i < argc && strcmp(argv[i], "--") == 0) {
            i++;
        }
    }
    if (ncmds == 0) {
        usage();
    }

    pin_cpu(cpu);
    nullfd = open("/dev/null", O_RDWR | O_CLOEXEC);
    if (nullfd < 0) {
        die("open /dev/null");
    }

    if (check) {
        int rc = check_cmds(cmds, ncmds, nullfd);
        close(nullfd);
        return rc;
    }

    printf("warmup %d  runs %d  cpu %d  clock CLOCK_MONOTONIC_RAW\n", warmup, runs, cpu);
    for (i = 0; i < ncmds; i++) {
        bench_cmd(&cmds[i], warmup, runs, nullfd);
    }
    close(nullfd);
    return 0;
}
