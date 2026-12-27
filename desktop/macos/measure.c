// Local diagnostic only. No process memory, window contents or session data.
// Process energy counters exclude components such as the display.
#include <CoreGraphics/CoreGraphics.h>
#include <libproc.h>
#include <mach/mach_time.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <unistd.h>

typedef struct rusage_info_v6 Usage;
typedef struct {
    uint64_t cpu, energy, wakes, footprint;
} Total;

static int read_group(int count, char **pids, uint64_t *starts, Total *sum) {
    *sum = (Total){0};
    for (int i = 0; i < count; i++) {
        Usage r = {0};
        if (proc_pid_rusage(atoi(pids[i]), RUSAGE_INFO_V6, (rusage_info_t *)&r) ||
            (starts[i] && starts[i] != r.ri_proc_start_abstime)) {
            fprintf(stderr, "Process %s changed or unavailable. Restart measurement.\n", pids[i]);
            return 0;
        }
        starts[i] = r.ri_proc_start_abstime;
        sum->cpu += r.ri_system_time + r.ri_user_time;
        sum->energy += r.ri_energy_nj;
        sum->wakes += r.ri_interrupt_wkups;
        sum->footprint += r.ri_phys_footprint;
    }
    return 1;
}

int main(int argc, char **argv) {
    char *end = NULL;
    long duration = argc > 1 ? strtol(argv[1], &end, 10) : 0;
    if (argc < 3 || duration < 1 || duration > 86400 || *end) {
        fprintf(stderr, "Expected duration 1..86400 seconds and PID list\n");
        return 1;
    }
    uint64_t *starts = calloc(argc - 2, sizeof(*starts));
    Total first, prev, now;
    if (!starts || !read_group(argc - 2, argv + 2, starts, &first)) return 1;
    mach_timebase_info_data_t tb;
    mach_timebase_info(&tb);
    double scale = 1e-9 * tb.numer / tb.denom;
    uint64_t t0 = mach_absolute_time(), t = t0;
    prev = first;
    double peak = first.footprint, dt = 0;
    fprintf(stderr, "Processes: %d. Starting footprint: %.1f MiB\n", argc - 2, peak / 1048576.);
    puts("seconds,main_display_asleep,cpu_pct,footprint_MiB,process_mW,interrupt_wakeups_per_sec");
    while (dt < duration) {
        unsigned step = duration - dt < 5 ? (unsigned)ceil(duration - dt) : 5;
        sleep(step);
        if (!read_group(argc - 2, argv + 2, starts, &now)) return 1;
        uint64_t next = mach_absolute_time();
        double interval = (next - t) * scale;
        dt = (next - t0) * scale;
        if (now.footprint > peak) peak = now.footprint;
        printf("%.2f,%d,%.3f,%.2f,%.3f,%.1f\n", dt, CGDisplayIsAsleep(CGMainDisplayID()),
            (now.cpu - prev.cpu) * scale * 100 / interval, now.footprint / 1048576.,
            (now.energy - prev.energy) * 1e-6 / interval, (now.wakes - prev.wakes) / interval);
        fflush(stdout);
        t = next;
        prev = now;
    }
    fprintf(stderr, "Mean CPU %.2f%%, mean process power %.2f mW, peak sampled footprint %.1f MiB\n",
        (now.cpu - first.cpu) * scale * 100 / dt, (now.energy - first.energy) * 1e-6 / dt,
        peak / 1048576.);
    free(starts);
}
