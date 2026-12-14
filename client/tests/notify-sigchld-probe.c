#include <signal.h>

/* Query only: changing the disposition can change child reaping semantics. */
int probe_sigchld_ignored(int *flags) {
    struct sigaction action;
    if (sigaction(SIGCHLD, 0, &action) != 0) return -1;
    *flags = action.sa_flags;
    return action.sa_handler == SIG_IGN;
}
