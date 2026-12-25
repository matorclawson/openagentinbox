// Unsent messages survive navigation and reload in this tab until sent, discarded or signed out.
export type Draft = {
  recipients: string[]; subject: string; body: string; intent: "fyi" | "request" | "urgent"; due: string;
  target?: {to: string; subject: string; id?: string};
};

const prefix = "openagentinbox.draft.";
// A File cannot be written to storage, so an attachment lasts only until the page is reloaded.
const files = new Map<string, File>();

export function loadDraft(key: string): Draft | null {
  try {
    const value = JSON.parse(sessionStorage.getItem(prefix + key) ?? "null");
    return value && Array.isArray(value.recipients) && typeof value.body === "string" ? value : null;
  } catch { return null; }
}
export function saveDraft(key: string, draft: Draft | null) {
  try {
    if (draft) sessionStorage.setItem(prefix + key, JSON.stringify(draft));
    else sessionStorage.removeItem(prefix + key);
  } catch { /* Without storage the draft lasts as long as the form. */ }
}
export const loadFile = (key: string) => files.get(key) ?? null;
export function saveFile(key: string, file: File | null) {
  if (file) files.set(key, file);
  else files.delete(key);
}
// Another owner in this tab, after an expiry or a sign-out elsewhere, must not see these.
export function claimDrafts(owner: string) {
  try {
    const marker = "openagentinbox.draft-owner";
    if (sessionStorage.getItem(marker) !== owner) clearDrafts();
    sessionStorage.setItem(marker, owner);
  } catch { /* Without storage there is nothing to leak. */ }
}
export function clearDrafts() {
  files.clear();
  try {
    for (const key of Object.keys(sessionStorage)) if (key.startsWith(prefix)) sessionStorage.removeItem(key);
  } catch { /* Nothing was stored. */ }
}
