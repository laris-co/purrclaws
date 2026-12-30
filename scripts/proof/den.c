// Which way of keeping the group "den" as the saved one holds, under no-new-privileges? (crates/server/src/core/den.rs)
//
//   1. setpriv --egid=den in the entrypoint, then an exec: gone on Linux 6.8, there on 7.0 (6.17 changed it)
//   2. the server starts as root and changes itself, with no exec behind it: there on both
//   3. a program that group den may run and not read: private (/proc shut) from its first instruction on, on both
//
//   gcc -static -o init scripts/proof/den.c
//   docker run --rm --cap-drop ALL --cap-add CHOWN --cap-add DAC_OVERRIDE --cap-add FOWNER --cap-add SETUID --cap-add SETGID \
//     --security-opt no-new-privileges -v $PWD/init:/init:ro ubuntu:24.04 /init
// Another kernel: the same program as the init of a small VM:
//   echo init | cpio -o -H newc | gzip > initrd.gz
//   qemu-system-x86_64 -enable-kvm -m 512 -nographic -no-reboot -kernel vmlinuz-6.8.0-31-generic -initrd initrd.gz -append "console=ttyS0 quiet panic=-1"
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/fsuid.h>
#include <sys/mount.h>
#include <sys/prctl.h>
#include <sys/ptrace.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <unistd.h>
#define PURR 1000
#define DEN 990
static const char *F = "/den/users.json";
static void ids(const char *w) { gid_t r, e, s; getresgid(&r, &e, &s); printf("  %-46s gid real=%d effective=%d saved=%d dumpable=%d\n", w, r, e, s, prctl(PR_GET_DUMPABLE)); fflush(stdout); }
static void try(const char *w) { int f = open(F, O_RDONLY); printf("  %-46s %s\n", w, f >= 0 ? "OPENS users.json" : strerror(errno)); fflush(stdout); if (f >= 0) close(f); }
static int run(void (*f)(void)) { fflush(stdout); pid_t p = fork(); if (!p) { f(); _exit(0); } int st; waitpid(p, &st, 0); return st; }
static char *me = "/proc/self/exe";
static void as_setpriv(void) { // what setpriv --reuid --rgid --egid --clear-groups --no-new-privs does, then its exec
  setgroups(0, NULL); setresgid(PURR, DEN, DEN); setresuid(PURR, PURR, PURR); prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
  ids("before the exec"); execl(me, "init", "server", NULL); perror("exec"); }
static void as_ours(void) { // the server is started as root and changes itself, without an exec behind it
  prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0); execl(me, "init", "rootserver", NULL); perror("exec"); }
static void serve(void) {
  prctl(PR_SET_DUMPABLE, 0, 0, 0, 0); ids("the server"); try("  outside"); setfsgid(DEN); try("  inside(den)"); setfsgid(PURR); try("  outside again");
  if (!fork()) { execl(me, "init", "child", NULL); _exit(1); } wait(NULL);
  setfsgid(DEN); if (!fork()) { execl(me, "init", "child", NULL); _exit(1); } wait(NULL); setfsgid(PURR); }
static void child(void) {
  ids("a child of the server"); try("  as it is"); printf("  %-46s %s\n", "  setegid(den)", setresgid(-1, DEN, -1) ? strerror(errno) : "GOT IT");
  setfsgid(DEN); printf("  %-46s %s\n", "  setfsgid(den)", setfsgid(-1) == DEN ? "GOT IT" : "refused"); try("  and then");
  char p[64]; for (const char **n = (const char *[]){"environ", "mem", "fd/1", 0}; *n; n++) { snprintf(p, 64, "/proc/%d/%s", getppid(), *n); int f = open(p, O_RDONLY); printf("    /proc/<server>/%-30s %s\n", *n, f >= 0 ? "OPEN" : strerror(errno)); }
  printf("  %-46s %s\n", "  ptrace(server)", ptrace(PTRACE_SEIZE, getppid(), 0, 0) ? strerror(errno) : "ATTACHED"); fflush(stdout); }
static void secret(void) { // a program that is not readable for group den: private from its first instruction when somebody inside the den starts it
  ids("started from inside the den"); }
static void starter(void) { prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0); setgroups(0, NULL); setresgid(PURR, PURR, DEN); setresuid(PURR, PURR, PURR);
  if (!fork()) { execl("/bun", "bun", "plain", NULL); perror("exec"); _exit(1); } wait(NULL);
  setfsgid(DEN); if (!fork()) { execl("/bun", "bun", "secret", NULL); perror("exec"); _exit(1); } wait(NULL); }
int main(int c, char **v) {
  if (c > 1 && !strcmp(v[1], "server")) { ids("after the exec"); setresgid(-1, PURR, -1); serve(); return 0; }
  if (c > 1 && !strcmp(v[1], "rootserver")) { setgroups(0, NULL); setresgid(PURR, PURR, DEN); setresuid(PURR, PURR, PURR); serve(); return 0; }
  if (c > 1 && !strcmp(v[1], "child")) { child(); return 0; }
  if (c > 1 && !strcmp(v[1], "secret")) { secret(); return 0; }
  if (c > 1 && !strcmp(v[1], "plain")) { ids("started as always"); return 0; }
  int vm = getpid() == 1 && access("/.dockerenv", F_OK);
  if (vm) { mkdir("/proc", 0755); mount("proc", "/proc", "proc", 0, 0); mkdir("/dev", 0755); mount("devtmpfs", "/dev", "devtmpfs", 0, 0); int o = open("/dev/console", O_RDWR); dup2(o, 1); dup2(o, 2); }
  struct utsname u; uname(&u); printf("\nkernel %s\n", u.release);
  mkdir("/den", 0770); chown("/den", 0, DEN); chmod("/den", 02770); int f = open(F, O_CREAT | O_WRONLY, 0600); write(f, "{}", 2); fchown(f, PURR, DEN); close(f);
  int a = open("/proc/self/exe", O_RDONLY), b = open("/bun", O_CREAT | O_WRONLY | O_TRUNC, 0755); char buf[65536]; for (ssize_t n; (n = read(a, buf, sizeof buf)) > 0;) write(b, buf, n); close(a); close(b); chown("/bun", 0, DEN); chmod("/bun", 0715);
  printf("1. setpriv --egid=den, then exec\n"); run(as_setpriv);
  printf("2. the server starts as root and drops by itself\n"); run(as_ours);
  printf("3. a program of mode 0715 root:den\n"); run(starter);
  fflush(stdout); if (vm) { sync(); reboot(RB_POWER_OFF); } return 0; }
