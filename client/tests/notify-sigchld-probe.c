#include <signal.h>
#include <sys/types.h>
#include <sys/wait.h>

/* Query only: changing the disposition can change child reaping semantics. */
int probe_sigchld_ignored(int *flags) {
    struct sigaction action;
    if (sigaction(SIGCHLD, 0, &action) != 0) return -1;
    *flags = action.sa_flags;
    return action.sa_handler == SIG_IGN;
}

/* Reap exactly this test child to simulate a competing waiter. */
int probe_reap_child(int pid) {
    int status;
    return waitpid((pid_t)pid, &status, 0) == (pid_t)pid && WIFEXITED(status) && WEXITSTATUS(status) == 0;
}
