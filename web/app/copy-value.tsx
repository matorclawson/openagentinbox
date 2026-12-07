"use client";
import { useState } from "react";

/** A value the person must carry somewhere else: on its own line, with a Copy button that says what happened. */
export function CopyValue({ value, label }: { value: string; label: string }) {
  const [state, set] = useState("Copy");
  return (
    <div className="copy-value">
      <pre aria-label={label}>{value}</pre>
      <button
        type="button"
        onClick={async () => {
          try {
            await navigator.clipboard.writeText(value);
            set("Copied");
          } catch {
            set("Select the value and copy it");
          }
        }}
      >
        {state}
      </button>
    </div>
  );
}
