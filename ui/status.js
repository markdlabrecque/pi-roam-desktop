// The status screen: it shows what the app last learned about the address.
const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);

function words(outcome, host) {
  // A tailnet name is long: its first label is the computer. An IP address stays whole.
  const name = /^[\d.]+$|^\[/.test(host) ? host : host.split(".")[0];
  switch (outcome?.kind) {
    case "name-not-found": return ["Tailscale looks off on this computer", "Turn it on. The app checks again every 10 seconds.", "wait"];
    case "no-answer": return [`${name} is not answering`, "It may be asleep or offline. The app checks again every 10 seconds.", "wait"];
    case "service-down": return [`Pi Roam is not running`, `${name} is on. Start it there (systemctl --user start pi-roam). The app checks again every 10 seconds.`, "down"];
    case "wrong-address": return ["Pi Roam refuses this address", `On ${name}, add it under Pi Roam's Settings → Public address, or change it here.`, "down"];
    case "other": return ["Pi Roam could not be reached", "The app checks again every 10 seconds.", "down"];
    case "ok": return ["Opening Pi Roam…", "", "checking"];
    default: return ["Checking the address…", "", "checking"];
  }
}

const set = (id, text) => { if ($(id).textContent !== text) $(id).textContent = text; };

async function render() {
  const { address, version, outcome, view } = await invoke("status");
  const about = view === "about";
  const editing = view === "address";
  const [title, help, tone] = about ? ["About Pi Roam", "", "calm"] : editing ? ["Change address", "", "calm"] : words(outcome, new URL(address).hostname);
  const beacon = document.querySelector(".beacon");
  if (!beacon.classList.contains(tone)) beacon.className = `beacon ${tone}`;
  set("title", title);
  set("help", help);
  set("detail", outcome?.kind === "other" && !view ? outcome.detail : "");
  $("detail").hidden = !$("detail").textContent;
  if (editing && $("form").hidden) {
    $("address").value = address;
    $("refused").hidden = true;
  }
  $("form").hidden = !editing;
  $("buttons").hidden = editing;
  $("retry").hidden = about;
  $("back").hidden = !about;
  set("about", `Version ${version} · ${address}`);
}

$("retry").onclick = () => invoke("retry").then(render);
$("change").onclick = () => invoke("hold").then(render);
$("cancel").onclick = () => invoke("back").then(render);
$("back").onclick = () => invoke("back").then(render);
$("form").onsubmit = (event) => {
  event.preventDefault();
  invoke("set_address", { address: $("address").value }).then(render, (reason) => {
    $("refused").textContent = reason;
    $("refused").hidden = false;
  });
};

// Each part rises in turn on first paint; the mode switch is the page's own.
document.querySelectorAll("main > *").forEach((node, i) => node.style.setProperty("--i", i));
const root = document.documentElement;
const theme = $("theme");
function showMode() {
  const dark = root.dataset.theme === "dark";
  theme.setAttribute("aria-pressed", String(dark));
  theme.setAttribute("aria-label", dark ? "Dark mode is on. Switch to light" : "Light mode is on. Switch to dark");
}
theme.onclick = () => {
  const next = root.dataset.theme === "dark" ? "light" : "dark";
  root.classList.add("theming");
  root.dataset.theme = next;
  try { localStorage.setItem("pi-roam-theme", next); } catch {}
  showMode();
  setTimeout(() => root.classList.remove("theming"), 420);
};
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", (event) => {
  let chose = null;
  try { chose = localStorage.getItem("pi-roam-theme"); } catch {}
  if (chose) return;
  root.dataset.theme = event.matches ? "dark" : "light";
  showMode();
});
showMode();

render();
setInterval(render, 500);
