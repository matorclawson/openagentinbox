// Set the palette before first paint, including on direct message links.
(() => {
  const key = "openagentinbox.appearance";
  const media = window.matchMedia("(prefers-color-scheme: dark)");
  let choice = "system";
  function apply(value) {
    choice = value === "light" || value === "dark" ? value : "system";
    document.documentElement.dataset.appearance = choice;
    document.documentElement.dataset.palette = choice === "system" ? (media.matches ? "dark" : "light") : choice;
    // Light putty is the default desk; dark applies only when chosen or the device asks for it.
    document.documentElement.dataset.zeoTheme = document.documentElement.dataset.palette;
  }
  try { apply(localStorage.getItem(key)); } catch { apply("system"); }
  media.addEventListener("change", () => apply(choice));
  window.addEventListener("storage", event => {
    if (event.key === key || event.key === null) apply(event.newValue);
  });
  window.addEventListener("inbox-appearance", event => {
    apply(event.detail);
    try { localStorage.setItem(key, choice); } catch { /* Use the in-memory selection. */ }
  });
})();
