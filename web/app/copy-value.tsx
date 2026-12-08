"use client";
import { useState } from "react";

/** A value the person must carry somewhere else: on its own line, with a Copy button that says what happened. */
export function CopyValue({ value, label }: { value: string; label: string }) {
  // What happened belongs to one value: a value that replaces it has not been copied.
  const [done, set] = useState({ value: "", text: "" });
  return (
    <div className="copy-value">
      <pre aria-label={label}>{value}</pre>
      <button
        type="button"
        onClick={async () => {
          try {
            await navigator.clipboard.writeText(value);
            set({ value, text: "Copied" });
          } catch {
            set({ value, text: "Select the value and copy it" });
          }
        }}
      >
        {done.value === value ? done.text : "Copy"}
      </button>
    </div>
  );
}
