// Runs before the page is drawn, so that the chosen mode shows from the first paint.
// The mode is the one the person chose, else the system's.
try {
  const chosen = localStorage.getItem("pi-roam-theme");
  document.documentElement.dataset.theme = chosen === "light" || chosen === "dark" ? chosen : matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
} catch {
  document.documentElement.dataset.theme = "light";
}
