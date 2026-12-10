"use client";
import { useState, type ReactNode } from "react";

/** A button that only asks; the action runs from the second button, next to what it will do. */
export function Confirm({ label, name, question, yes, disabled, run }: { label: string; name?: string; question: ReactNode; yes: string; disabled?: boolean; run: () => void }) {
  const [asking, ask] = useState(false);
  if (!asking) return <button type="button" aria-label={name} disabled={disabled} onClick={() => ask(true)}>{label}</button>;
  return <div className="confirm" role="group" aria-label={"Confirm: " + (name ?? label)}>
    <p>{question}</p>
    <button type="button" className="destructive" disabled={disabled} onClick={() => { ask(false); run() }}>{yes}</button>
    <button type="button" onClick={() => ask(false)}>Cancel</button>
  </div>;
}
