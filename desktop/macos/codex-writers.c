// Keep the Darwin-specific libproc layouts in the system SDK. Query only
// this user's codex processes. Never open or duplicate their descriptors.
#include <libproc.h>
#include <stdlib.h>
#include <string.h>
#include <sys/fcntl.h>
#include <sys/proc_info.h>
#include <unistd.h>

typedef void (*visitor)(void *, const char *);

static void scan_files(pid_t pid, visitor visit, void *context) {
  int size = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, NULL, 0);
  if (size <= 0 || size > 16 * 1024 * 1024) return;
  size += 32 * sizeof(struct proc_fdinfo);
  struct proc_fdinfo *fds = malloc(size);
  if (!fds) return;
  int bytes = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, fds, size);
  for (int i = 0; i < bytes / (int)sizeof(*fds); i++) {
    if (fds[i].proc_fdtype != PROX_FDTYPE_VNODE) continue;
    struct vnode_fdinfowithpath file;
    if (proc_pidfdinfo(pid, fds[i].proc_fd, PROC_PIDFDVNODEPATHINFO,
                       &file, sizeof(file)) != sizeof(file)) continue;
    if (!(file.pfi.fi_openflags & FWRITE)) continue;
    file.pvip.vip_path[sizeof(file.pvip.vip_path) - 1] = 0;
    const char *base = strrchr(file.pvip.vip_path, '/');
    if (base && !strncmp(base, "/rollout-", 9)) visit(context, file.pvip.vip_path);
  }
  free(fds);
}

void fam_codex_writers(visitor visit, void *context) {
  int size = proc_listpids(PROC_UID_ONLY, getuid(), NULL, 0);
  if (size <= 0 || size > 16 * 1024 * 1024) return;
  size += 32 * sizeof(pid_t);
  pid_t *pids = malloc(size);
  if (!pids) return;
  int bytes = proc_listpids(PROC_UID_ONLY, getuid(), pids, size);
  for (int i = 0; i < bytes / (int)sizeof(*pids); i++) {
    char name[256] = {0};
    if (proc_name(pids[i], name, sizeof(name)) > 0 && !strcmp(name, "codex"))
      scan_files(pids[i], visit, context);
  }
  free(pids);
}
