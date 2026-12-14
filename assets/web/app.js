// HomeNet Watch web page: shows the state and sends button presses.
"use strict";
let state = null;
let filter = "all";

const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

function ago(t) {
  if (!t) return "never";
  const s = Math.max(0, state.now - t);
  if (s < 60) return "just now";
  if (s < 3600) return Math.floor(s / 60) + " min ago";
  if (s < 86400) return Math.floor(s / 3600) + " h ago";
  return Math.floor(s / 86400) + " days ago";
}

function toast(msg) {
  const el = $("toast");
  el.textContent = msg;
  el.classList.remove("hidden");
  clearTimeout(toast.t);
  toast.t = setTimeout(() => el.classList.add("hidden"), 5000);
}

async function post(path, body) {
  try {
    const r = await fetch(path, { method: "POST", headers: { "X-HomeNet": "1", "Content-Type": "text/plain" }, body: body ?? "" });
    const j = await r.json();
    toast(j.message || (j.ok ? "Done." : "That didn't work."));
    setTimeout(load, 800);
  } catch (e) {
    toast("HomeNet Watch didn't answer.");
  }
}

function card(id, value, sub, cls) {
  $("v-" + id).textContent = value;
  if (sub !== null) $("s-" + id).textContent = sub;
  $("c-" + id).className = "card " + cls;
}

function render() {
  const s = state;
  const c = s.counts;
  $("where").textContent = s.host ? "on " + s.host : "";
  $("ver").textContent = "Version " + s.version + ".";
  const inet = { online: ["Connected", "good"], attention: ["Slow", "warn"], offline: ["Down", "bad"] }[s.internet] || ["Checking", ""];
  card("internet", inet[0], s.internet_ms != null ? "Response " + s.internet_ms + " ms" : "", inet[1]);
  card("online", c.online, "of " + c.total + " devices", "good");
  card("attention", c.attention, null, c.attention ? "warn" : "");
  card("offline", c.offline, null, c.offline ? "bad" : "");

  // red banner: offline devices
  const down = s.devices.filter((d) => d.status === "offline");
  const ban = $("banner");
  if (down.length) {
    ban.textContent = down.slice(0, 3).map((d) => d.name).join(", ") + (down.length > 3 ? " and " + (down.length - 3) + " more" : "") + (down.length === 1 ? " is" : " are") + " not responding.";
    ban.classList.remove("hidden");
  } else ban.classList.add("hidden");

  // update
  const u = s.update;
  const up = $("update");
  if (u.installed) {
    up.innerHTML = '<span>Version ' + esc(u.latest) + ' is installed.</span><button class="primary" id="btn-restart">Restart now</button>';
    up.classList.remove("hidden");
    $("btn-restart").onclick = () => post("/api/restart");
  } else if (u.installing) {
    up.innerHTML = "<span>Downloading version " + esc(u.latest) + "&hellip; " + Math.round(u.progress * 100) + "%</span>";
    up.classList.remove("hidden");
  } else if (u.available) {
    up.innerHTML = "<span>HomeNet Watch " + esc(u.latest) + ' is ready (you have ' + esc(s.version) + ').</span><button class="primary" id="btn-install">Install</button>' + (u.error ? ' <span class="when">' + esc(u.error) + "</span>" : "");
    up.classList.remove("hidden");
    $("btn-install").onclick = () => post("/api/update");
  } else up.classList.add("hidden");

  // alerts
  $("unseen").textContent = c.unseen ? c.unseen : "";
  $("alerts").innerHTML = s.alerts.length
    ? s.alerts
        .map((a) => '<li class="' + (a.seen ? "seen" : "") + '"><span class="bar lv-' + a.level + '"></span><div><div class="msg"><b>' + esc(a.device) + "</b> &mdash; " + esc(a.message) + '</div><div class="when">' + esc(a.title) + " &middot; " + ago(a.t) + "</div></div></li>")
        .join("")
    : '<li><div class="msg">No alerts.</div></li>';

  // devices
  const q = $("search").value.trim().toLowerCase();
  const list = s.devices.filter((d) => (filter === "all" || d.status === "offline" || d.status === "attention") && (!q || (d.name + " " + d.ip + " " + d.room + " " + d.kind + " " + d.maker).toLowerCase().includes(q)));
  $("devices").innerHTML = list.length
    ? list
        .map(
          (d) =>
            '<div class="dev st-' + d.status + '"><span class="dot"></span><div><div class="n">' + esc(d.name) + '</div><div class="d">' + esc(d.ip) + " &middot; " + esc(d.kind) + (d.room ? " &middot; " + esc(d.room) : "") + '</div></div><div class="right">' + (d.status === "offline" ? "offline<br><span class=\"d\">seen " + ago(d.last_seen) + "</span>" : d.ms != null ? d.ms + " ms" : esc(d.status)) + (d.uptime != null && d.status !== "offline" ? '<br><span class="d">' + d.uptime + "% up</span>" : "") + "</div></div>"
        )
        .join("")
    : '<div class="d">Nothing matches.</div>';

  $("btn-monitor").textContent = s.monitoring ? "Pause monitoring" : "Resume monitoring";
  $("btn-scan").disabled = s.scanning;
  $("btn-scan").textContent = s.scanning ? "Scanning…" : "Scan network";
  $("speed").textContent = s.speed ? "Last speed test: " + s.speed.down + " down / " + s.speed.up + " up Mb/s (" + ago(s.speed.t) + ")" : "";
}

async function load() {
  try {
    const r = await fetch("/api/state", { cache: "no-store" });
    if (!r.ok) return;
    state = await r.json();
    render();
  } catch (e) {
    /* the Pi is restarting or out of reach; try again next time */
  }
}

$("btn-check").onclick = () => post("/api/check");
$("btn-scan").onclick = () => post("/api/scan");
$("btn-seen").onclick = () => post("/api/seen");
$("btn-monitor").onclick = () => post("/api/monitoring", state && state.monitoring ? "off" : "on");
$("btn-password").onclick = () => {
  const p = prompt("New password for this page (at least 8 characters):");
  if (p === null) return;
  const again = prompt("Type it again:");
  if (p !== again) return toast("The two passwords didn't match.");
  post("/api/password", JSON.stringify({ new: p }));
};
$("search").oninput = () => state && render();
document.querySelectorAll(".chip").forEach((b) =>
  b.addEventListener("click", () => {
    document.querySelectorAll(".chip").forEach((x) => x.classList.remove("on"));
    b.classList.add("on");
    filter = b.dataset.f;
    if (state) render();
  })
);
load();
setInterval(load, 10000);
