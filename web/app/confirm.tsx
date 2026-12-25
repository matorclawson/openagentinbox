"use client";
import { useRef, useState, type ReactNode } from "react";

/** A button that only asks; the action runs from the second button, next to what it will do. */
export function Confirm({ label, name, question, yes, disabled, run }: { label: string; name?: string; question: ReactNode; yes: string; disabled?: boolean; run: () => void }) {
  const [asking, ask] = useState(false);
  const declined = useRef(false);
  const cancel = () => { declined.current = true; ask(false) };
  // Each step replaces the button that had focus, so focus moves with it: to Cancel, then back.
  if (!asking) return <button type="button" aria-label={name} disabled={disabled} onClick={() => ask(true)}
    ref={button => { if (button && declined.current) { declined.current = false; button.focus() } }}>{label}</button>;
  return <div className="confirm" role="group" aria-label={"Confirm: " + (name ?? label)}
    onKeyDown={event => { if (event.key === "Escape") { event.stopPropagation(); cancel() } }}>
    <p>{question}</p>
    <button type="button" className="destructive" disabled={disabled} onClick={event => {
      // The trigger may be disabled or replaced while this runs, so focus the row's selector.
      event.currentTarget.closest(".revoke-row")?.querySelector("select")?.focus();
      ask(false); run() }}>{yes}</button>
    <button type="button" autoFocus onClick={cancel}>Cancel</button>
  </div>;
}
