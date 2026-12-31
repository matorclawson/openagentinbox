import {useEffect, useRef} from "react";
import {X} from "lucide-react";

const rows = [
  ["⌘K or Ctrl+K", "Search pages and inboxes"],
  ["J / K", "Move to the next or previous message"],
  ["Enter", "Open the focused message"],
  ["/", "Search the open mailbox"],
  ["⌘Enter or Ctrl+Enter", "Send internally or review external email"],
  ["↑ ↓ and Enter", "Choose a search result"],
  ["Esc", "Close a dialog"],
  ["?", "Show these shortcuts"],
];

export function ShortcutSheet() {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    function open(event: KeyboardEvent) {
      const target = event.target as HTMLElement;
      if (event.key !== "?" || event.metaKey || event.ctrlKey || event.altKey ||
          target.closest("input,textarea,select,[contenteditable=true]") || document.querySelector("dialog[open]")) return;
      event.preventDefault();
      dialog.current?.showModal();
    }
    window.addEventListener("keydown", open);
    return () => window.removeEventListener("keydown", open);
  }, []);
  return <dialog className="inbox-dialog" ref={dialog} aria-labelledby="shortcuts-title">
    <div className="inbox-dialog-heading"><h2 id="shortcuts-title">Keyboard shortcuts</h2>
      <button type="button" aria-label="Close keyboard shortcuts" onClick={() => dialog.current?.close()}><X size={18}/></button></div>
    <dl className="shortcut-list">{rows.map(([keys, action]) => <div key={keys}><dt><kbd>{keys}</kbd></dt><dd>{action}</dd></div>)}</dl>
  </dialog>;
}
