// What the updater service and the daemon say, read defensively: during an upgrade either may
// answer with a proxy's error page or not at all, and none of that is shown to the owner.

export type Offer = {
  current: string; latest: string; commit: string; releasedAt: string; available: boolean;
  sha256: string;               // of the installer, "" from an updater that does not say
};
export type Attempt = { version: string; state: string; error: string };
export type Past = { from: string; to: string; result: string; at: number };
export type Updater =
  | { kind: "absent" }        // this server has no updater, or its proxy does not route to it
  | { kind: "unreachable" }   // restarting, or otherwise not answering
  | { kind: "answer"; offer: Offer | null; problem: string; pending: boolean; attempt: Attempt | null; history: Past[] };

const text = (value: unknown) => typeof value === "string" ? value : "";
const object = (value: unknown): Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : {};

export function parse(body: string): Record<string, unknown> {
  try { return object(JSON.parse(body)); } catch { return {}; }
}

/** `GET /api/updates`. A server without the route answers 404 from the daemon. */
export function updater(status: number, body: string): Updater {
  if (status === 404) return { kind: "absent" };
  const data = parse(body);
  if ((status !== 200 && status !== 502) || typeof data.pending !== "boolean") return { kind: "unreachable" };
  const offer = status === 200 && text(data.current) && text(data.latest)
    ? { current: text(data.current), latest: text(data.latest), commit: text(data.commit),
        releasedAt: text(data.released_at), available: data.update_available === true,
        sha256: /^[0-9a-f]{64}$/.test(text(data.sha256)) ? text(data.sha256) : "" }
    : null;
  const tried = object(data.attempt);
  return {
    kind: "answer", offer, problem: offer ? "" : text(data.error) || "Could not check for updates",
    pending: data.pending,
    history: (Array.isArray(data.history) ? data.history : []).map(object)
      .map(past => ({ from: text(past.from), to: text(past.to), result: text(past.result), at: typeof past.at === "number" ? past.at : 0 }))
      .filter(past => past.from && past.to && past.result),
    attempt: text(tried.version) ? { version: text(tried.version), state: text(tried.state), error: text(tried.error) } : null,
  };
}

export type Upgrade = { step: "working" } | { step: "ended" } | { step: "done" } | { step: "failed"; why: string };

/**
 * The version being followed, "" while it is not known. The updater does not say what a waiting
 * request asks for: only a running attempt, or the last one once nothing waits, names it.
 */
export function follow(target: string, state: Updater): string {
  if (target || state.kind !== "answer" || !state.attempt) return target;
  return state.pending === (state.attempt.state === "running") ? state.attempt.version : "";
}

/**
 * Where the upgrade to `target` stands. The installed version alone does not end it: the updater
 * checks the new release after it starts answering, and can still switch back.
 */
export function upgrade(target: string, installed: string, state: Updater): Upgrade {
  if (state.kind !== "answer" || state.pending) return { step: "working" };
  if (!target) return { step: "ended" };
  if (state.attempt?.version !== target) return { step: "working" };
  if (state.attempt.state === "failed") {
    const why = state.attempt.error || `the upgrade to ${target} did not finish`;
    return { step: "failed", why: why[0].toUpperCase() + why.slice(1) };
  }
  return state.attempt.state === "done" && installed === target ? { step: "done" } : { step: "working" };
}

export const shortCommit = (commit: string) => /^[0-9a-f]{40}$/.test(commit) ? commit.slice(0, 12) : "";

export function releaseDate(value: string) {
  const at = new Date(value);
  return value && Number.isFinite(at.getTime()) ? at.toLocaleDateString(undefined, { dateStyle: "medium" }) : "";
}

/** The published notes of a release, only for a version that is one. */
export function notesLink(version: string): string {
  const id="(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][A-Za-z0-9-]*)";
  const valid=new RegExp("^(?:0|[1-9][0-9]*)(?:[.](?:0|[1-9][0-9]*)){2}(?:-"+id+"(?:[.]"+id+")*)?$");
  return version.length<=48 && valid.test(version) ? "https://github.com/rodriveracom/openagentinbox/releases/tag/v" + version : "";
}
