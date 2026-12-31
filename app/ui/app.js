"use strict";
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);
const NAMES = { pc: "PC", frame: "Frame" };
let rows = [], held = [], picked = new Set(), demo = false, ready = false;
let tab = "all", sort = { by: "title", down: false }, last = null, running = false, askFirst = false;

// Song titles come from strangers, so text always goes in as text, never as HTML.
function el(tag, props = {}, ...kids) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...kids.filter((k) => k || k === 0));
  return node;
}
const btn = (label, onclick, className = "") => el("button", { onclick, className, type: "button" }, label);
const count = (n, one = "song", many = "songs") => `${n} ${n === 1 ? one : many}`;
const megabytes = (n) => `${Math.max(1, Math.round(n / 1e6))} MB`;

let toastTimer;
function toast(message, undo) {
  $("toast").replaceChildren(message, ...(undo ? [btn("Undo", () => { $("toast").hidden = true; undo(); })] : []));
  $("toast").hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => ($("toast").hidden = true), 6000);
}
async function busy(button, job) {
  button.disabled = true;
  try { return await job(); } catch (e) { toast(String(e)); } finally { button.disabled = false; }
}
function show(...content) {
  $("dialog-body").replaceChildren(...content.filter(Boolean));
  if (!$("dialog").open) $("dialog").showModal();
  $("dialog").scrollTop = 0; // focus on a button can scroll the heading away
}
const close = () => $("dialog").close();

// ---- setup ----
const body = (step) => document.querySelector(`#${step} .body`);
function choices(folders, pick) {
  return folders.map((f) => {
    const b = btn("", () => busy(b, () => pick(f.path)), "choice");
    b.append(f.label, el("small", {}, `${count(f.songs)} · ${f.path}`));
    return b;
  });
}
async function showSetup() {
  $("list").hidden = true;
  $("setup").hidden = false;
  let now;
  try { now = await invoke("setup"); } catch (e) { return toast(String(e)); }
  const done = { "step-pc": now.pc_folder, "step-pair": now.headset, "step-frame": now.frame_folder };
  for (const [id, value] of Object.entries(done)) $(id).classList.toggle("done", !!value);
  $("open").disabled = !Object.values(done).every(Boolean);

  if (now.pc_folder) body("step-pc").replaceChildren(el("p", { className: "path soft" }, now.pc_folder), btn("Change", pickPc));
  else pickPc();
  if (now.headset) body("step-pair").replaceChildren(el("p", { className: "soft" }, `Paired (${now.headset})`), btn("Pair again", pairHelp));
  else pairHelp();
  if (!now.headset) body("step-frame").replaceChildren(el("p", { className: "soft" }, "Pair your headset first."));
  else if (now.frame_folder) body("step-frame").replaceChildren(el("p", { className: "path soft" }, now.frame_folder), btn("Change", pickFrame));
  else body("step-frame").replaceChildren(btn("Find song folders", pickFrame));
}
async function pickPc() {
  const at = body("step-pc");
  at.replaceChildren(el("p", { className: "soft" }, "Looking for song folders…"));
  const save = async (path) => { await invoke("set_pc_folder", { path }); await showSetup(); };
  const found = await invoke("pc_folders").catch(() => []);
  const browse = btn("Choose a folder…", () => busy(browse, async () => {
    const path = await invoke("browse_pc_folder");
    if (path) await save(path);
  }));
  at.replaceChildren(
    el("p", { className: "soft" }, found.length ? "Which songs do you want to sync?" : "No Beat Saber songs were found in the usual places."),
    ...choices(found, save), browse);
}
function pairHelp() {
  const at = body("step-pair");
  const typed = el("input", { type: "text", placeholder: "Headset IP address", ariaLabel: "Headset IP address" });
  const results = el("div");
  const find = btn("Find my headset", () => busy(find, async () => {
    results.replaceChildren(el("p", { className: "soft" }, "Looking on your network…"));
    let found;
    try { found = await invoke("discover"); } catch (e) { results.replaceChildren(el("p", {}, String(e))); return; }
    results.replaceChildren(
      ...found.map((f) => { const b = btn(`Pair with ${f.name} (${f.address})`, () => pair(b, f.address), "choice"); return b; }),
      el("p", { className: "soft" }, found.length ? "Not listed? Type its address:" : "No headset found. Check that it is awake and on the same network, or type its address:"),
      el("div", { className: "row" }, typed, (() => { const b = btn("Pair", () => typed.value.trim() && pair(b, typed.value)); return b; })()));
  }), "main");
  at.replaceChildren(
    el("p", {}, "In the headset, open Settings:"),
    el("p", { className: "soft" }, "1. Under System, turn on Developer Mode."),
    el("p", { className: "soft" }, "2. Under Developer, choose “Pair new host” and leave it open."),
    find, results);
}
const ANSWERS = {
  declined: "The headset said no. Try again and accept the request.",
  timedOut: "Nobody accepted the request in time. Try again.",
  notReady: "Open “Pair new host” in the headset’s Developer settings, then try again.",
  unreachable: "No headset in Developer Mode answered there.",
  unknown: "The headset did not give a clear answer. Try again.",
};
const pair = (button, address) => busy(button, async () => {
  toast("Put on your headset and accept the request.");
  const answer = await invoke("pair_headset", { address });
  if (answer === "approved") { toast("Paired."); await showSetup(); } else toast(ANSWERS[answer]);
});
async function pickFrame() {
  const at = body("step-frame");
  at.replaceChildren(el("p", { className: "soft" }, "Looking on the headset…"));
  try {
    const found = await invoke("frame_folders");
    at.replaceChildren(
      el("p", { className: "soft" }, found.length ? "Which songs do you want to sync?" : "No Beat Saber song folder was found. Install Beat Saber on the headset and start it once."),
      ...choices(found, async (path) => { await invoke("set_frame_folder", { path }); await showSetup(); }),
      btn("Look again", pickFrame));
  } catch (e) {
    at.replaceChildren(el("p", {}, String(e)), btn("Try again", pickFrame));
  }
}

// ---- songs ----
async function openSongs(isDemo) {
  demo = isDemo;
  rows = []; held = []; covers = new Map(); picked.clear(); tab = "all";
  $("search").value = "";
  $("toast").hidden = true;
  $("demo-note").hidden = !demo;
  $("setup").hidden = true;
  $("list").hidden = false;
  await load(() => invoke("open_songs", { demo }), () => openSongs(isDemo));
}
/** Reads both devices. The headset is often asleep, so failing is an ordinary state with a way on. */
async function load(job, again) {
  ready = false;
  for (const [id, picture] of covers) if (!picture) covers.delete(id); // reading again also retries these
  $("trouble").hidden = true;
  draw();
  try {
    take(await job());
    ready = true;
  } catch (e) {
    $("trouble").hidden = false;
    $("trouble").querySelector("p").textContent = `${e} If your Frame is asleep, put it on to wake it.`;
    $("trouble").querySelector("button").onclick = again;
  }
  draw();
}
function take(snapshot) {
  rows = snapshot.rows;
  held = snapshot.held;
  askFirst = snapshot.ask_first;
  const ids = new Set(rows.map((r) => r.id));
  picked = new Set([...picked].filter((id) => ids.has(id)));
}
const song = (r) => r.pc[0] || r.frame[0];
const missing = (r) => ({ pcOnly: "frame", frameOnly: "pc" })[r.status];
const builtIn = (r) => [...r.pc, ...r.frame].some((s) => s.built_in);
const waiting = (r) => ["frame", "pc", "ready"].includes(groupOf(r));
/** Picking an undecided song by hand is an answer, so the bar may copy it. "Sync all" may not. */
const canCopy = (r) => waiting(r) || r.undecided;
/** "Only on PC" and "Only on Frame" are keyed by where Sync will copy the song, and named by where it is
 * now. While the user is asked first, "To decide" and "Approved" take their place: most songs on one
 * device are then undecided, and "Only on PC 0" would be untrue. */
const GROUPS = { look: "Needs a look", ask: "To decide", ready: "Approved", frame: "Only on PC", pc: "Only on Frame", stays: "Not syncing", both: "On both" };
function groupOf(r) {
  if (r.status === "different" || r.status === "problem") return "look";
  if (r.status === "both") return "both";
  return builtIn(r) || r.keep_off.includes(missing(r)) ? "stays" : r.undecided ? "ask" : askFirst ? "ready" : missing(r);
}
const HIDDEN = () => (askFirst ? ["frame", "pc"] : ["ask", "ready"]);
const COLUMNS = {
  title: ["Song", (s) => s.title], artist: ["Artist", (s) => s.artist], mapper: ["Mapper", (s) => s.mapper],
  on: ["On", (s, r) => (r.pc.length && r.frame.length ? "Both" : r.pc.length ? "PC" : "Frame")], size: ["Size", (s) => s.size],
};
function shown() {
  const q = $("search").value.trim().toLowerCase();
  const value = COLUMNS[sort.by][1];
  const order = (a, b) => {
    const x = value(song(a), a), y = value(song(b), b);
    return (typeof x === "number" ? x - y : x.localeCompare(y)) * (sort.down ? -1 : 1) || song(a).title.localeCompare(song(b).title);
  };
  const keys = Object.keys(GROUPS);
  return rows.filter((r) => (tab === "all" || groupOf(r) === tab) &&
    (!q || [...r.pc, ...r.frame].some((s) => `${s.title} ${s.artist} ${s.mapper} ${s.folder}`.toLowerCase().includes(q))))
    .sort((a, b) => keys.indexOf(groupOf(a)) - keys.indexOf(groupOf(b)) || order(a, b));
}
function note(r) {
  const twice = ["pc", "frame"].filter((d) => r[d].length > 1).map((d) => `${r[d].length} copies on your ${NAMES[d]}.`);
  if (r.status === "different") twice.push("Different versions. Delete one, then sync the other.");
  if (r.status === "problem") for (const d of ["pc", "frame"]) for (const s of r[d]) if (s.problem) twice.push(`${NAMES[d]}: ${s.problem}`);
  if (builtIn(r)) twice.push("Comes with the game.");
  if (r.status === "both" && r.keep_off.length) twice.push(`Set not to sync to ${r.keep_off.map((d) => NAMES[d]).join(" or ")}.`);
  return twice.join(" ");
}
function draw() {
  const n = Object.fromEntries(Object.keys(GROUPS).map((k) => [k, 0]));
  for (const r of rows) n[groupOf(r)]++;
  if (tab !== "all" && !n[tab]) tab = "all";
  $("tabs").replaceChildren(...[["all", "All", rows.length], ...Object.entries(GROUPS).map(([k, label]) => [k, label, n[k]])]
    .filter(([k, , c]) => c || (k !== "look" && !HIDDEN().includes(k)))
    .map(([key, label, c]) => {
      const b = btn("", () => { tab = key; $("scroll").scrollTop = 0; draw(); }, key === "look" ? "warn" : "");
      b.append(`${label} `, el("span", {}, String(c)));
      b.ariaPressed = String(tab === key);
      b.disabled = !c && key !== "all";
      return b;
    }));
  const list = shown(), all = el("input", { type: "checkbox", id: "tick-all", ariaLabel: "Select all shown songs" });
  all.onchange = () => pick(list, all.checked);
  $("heads").replaceChildren(el("th", { className: "c-tick" }, all), el("th", { className: "c-cover" }, el("span", { className: "sr" }, "Cover")), ...Object.entries(COLUMNS).map(([key, [label]]) => {
    const now = sort.by === key;
    const head = el("th", { className: `c-${key}` }, btn("", () => {
      sort = { by: key, down: now ? !sort.down : key === "size" };
      draw();
    }));
    head.firstChild.append(...(key === "on" ? [el("span", {}, "PC"), el("span", {}, "Frame")] : [label]), now ? (sort.down ? " ↓" : " ↑") : "");
    if (now) head.ariaSort = sort.down ? "descending" : "ascending";
    return head;
  }), el("th", { className: "c-do" }, el("span", { className: "sr" }, "Actions")));
  const focused = document.activeElement?.closest?.(".song")?.dataset.id;
  const out = tab === "ask" && list.length ? [askNote(list)] : [];
  let group = null;
  for (const r of list) {
    if (tab === "all" && groupOf(r) !== group) {
      group = groupOf(r);
      out.push(el("tr", { className: "group" }, el("th", { colSpan: 8 }, GROUPS[group], el("span", {}, String(list.filter((x) => groupOf(x) === group).length)))));
      if (group === "ask") out.push(askNote(list));
    }
    out.push(drawSong(r));
  }
  $("rows").replaceChildren(...out);
  loadCovers();
  if (focused) boxes().find((b) => b.closest("tr").dataset.id === focused)?.focus({ preventScroll: true });
  $("empty").hidden = !ready || list.length > 0;
  $("empty").textContent = rows.length ? "No songs match." : "No songs yet. Add some in BSManager, then check for changes.";
  $("rescan").disabled = $("open-held").disabled = $("ask-first").disabled = !ready;
  $("ask-first").ariaPressed = String(askFirst);
  $("list").classList.toggle("asking", askFirst);
  $("open-held").textContent = held.length ? `Trash (${held.length})` : "Trash";
  drawBar();
}
/** Says why these songs wait, and offers the two ways out. */
function askNote(list) {
  const open = list.filter((r) => r.undecided);
  return el("tr", { className: "note" }, el("td", { colSpan: 8 }, "Sync all copies only the songs you approve.",
    btn(`Approve all ${open.length}`, () => setSync(open, true)), btn("Stop asking", () => setAskFirst(false))));
}
/** A full square: the song is there. An outline: Sync will put it there. A dash: not there. */
function whereCell(r) {
  const state = (d) => (r[d].length ? "has" : waiting(r) && missing(r) === d ? "gets" : "no");
  const words = { has: "has it", gets: "gets it with the next sync", no: "does not have it" };
  const say = ["pc", "frame"].map((d) => `${NAMES[d]} ${words[state(d)]}`).join(", ");
  return el("td", { className: "c-on", title: say }, el("i", { className: `pc ${state("pc")}` }), el("i", { className: `frame ${state("frame")}` }), el("span", { className: "sr" }, say));
}

// ---- cover art ----
// Fetched one at a time, only for rows on screen, and kept small. A song without one stays blank.
let covers = new Map(), fetching = false;
async function loadCovers() {
  if (fetching) return;
  fetching = true;
  let failed = 0; // one bad picture is skipped; three in a row means the headset is gone
  try {
    while (failed < 3) {
      const view = $("scroll").getBoundingClientRect(), into = covers;
      const row = running ? null : [...document.querySelectorAll(".song")].find((n) => {
        const at = n.getBoundingClientRect();
        return !into.has(n.dataset.id) && at.bottom > view.top && at.top < view.bottom;
      });
      if (!row) return;
      const id = row.dataset.id;
      let picture = null;
      try {
        const bytes = new Uint8Array(await invoke("cover", { id }));
        failed = 0;
        if (bytes.length) picture = await small(bytes).catch(() => null);
      } catch { failed++; }
      into.set(id, picture);
      const now = [...document.querySelectorAll(".song")].find((n) => n.dataset.id === id);
      if (picture && into === covers) now?.querySelector(".c-cover").replaceChildren(picture);
    }
  } finally { fetching = false; }
}
async function small(bytes) {
  const whole = await createImageBitmap(new Blob([bytes]));
  const side = Math.min(whole.width, whole.height), canvas = el("canvas", { width: 64, height: 64 });
  const pen = canvas.getContext("2d");
  pen.imageSmoothingQuality = "high";
  pen.drawImage(whole, (whole.width - side) / 2, (whole.height - side) / 2, side, side, 0, 0, 64, 64);
  whole.close();
  return canvas;
}

function drawSong(r) {
  const s = song(r), why = note(r);
  const box = el("input", { type: "checkbox", checked: picked.has(r.id), ariaLabel: `Select ${s.title}` });
  const node = el("tr", { className: picked.has(r.id) ? "song on" : "song" },
    el("td", { className: "c-tick" }, box),
    el("td", { className: "c-cover" }, covers.get(r.id)),
    el("td", { className: "c-title", title: s.folder }, s.title, why && el("div", { className: "note" }, why)),
    el("td", { className: "c-artist", title: s.artist }, s.artist), el("td", { className: "c-mapper", title: s.mapper }, s.mapper),
    whereCell(r), el("td", { className: "c-size" }, megabytes(s.size)),
    el("td", { className: "c-do" }, r.undecided && btn("Approve", () => setSync([r], true), "answer"),
      canSwitch(r) && (canCopy(r) ? btn("Don’t sync", () => setSync([r], false), r.undecided ? "answer" : "") : btn("Allow sync", () => setSync([r], true))), btn("Delete", () => askDelete([r]))));
  node.dataset.id = r.id;
  node.onclick = (e) => {
    if (e.target.closest("button")) return;
    const on = !picked.has(r.id), list = shown(), from = list.findIndex((x) => x.id === last), to = list.findIndex((x) => x.id === r.id);
    pick(e.shiftKey && from >= 0 ? list.slice(Math.min(from, to), Math.max(from, to) + 1) : [r], on);
    last = r.id;
    box.focus({ preventScroll: true });
  };
  return node;
}

// ---- selecting ----
const boxes = () => [...document.querySelectorAll(".song .c-tick input")];
function pick(list, on) {
  for (const r of list) on ? picked.add(r.id) : picked.delete(r.id);
  drawBar();
  // The browser finishes a checkbox click after this, so set the ticks once it has.
  setTimeout(() => { for (const b of boxes()) mark(b); });
  for (const b of boxes()) mark(b);
}
function mark(box) {
  const row = box.closest("tr");
  box.checked = picked.has(row.dataset.id);
  row.classList.toggle("on", box.checked);
}
const chosen = () => rows.filter((r) => picked.has(r.id));
/** The bar acts on the selection when there is one, and on everything when there is not. */
function drawBar() {
  const some = picked.size > 0, go = some ? chosen().filter(canCopy) : rows.filter(waiting);
  $("clear").hidden = $("delete").hidden = $("skip").hidden = !some;
  $("approve").hidden = !chosen().some((r) => r.undecided);
  const open = rows.filter((r) => r.undecided).length;
  $("skip").disabled = !chosen().some(canSwitch);
  $("skip").textContent = go.length || !some ? "Don’t sync" : "Allow sync";
  const size = go.reduce((sum, r) => sum + song(r).size, 0);
  $("state").textContent = some ? `${picked.size} selected` : !ready ? ($("trouble").hidden ? "Checking your PC and Frame…" : "Not connected")
    : go.length ? megabytes(size) : open ? "Nothing approved to sync" : rows.length ? "All synced" : "";
  $("sync").disabled = !ready || !go.length;
  $("sync").textContent = go.length ? `Sync ${some ? "" : "all "}${go.length}` : "Sync";
  const list = shown(), all = $("tick-all"), ticked = list.filter((r) => picked.has(r.id)).length;
  if (all) { all.checked = ticked > 0 && ticked === list.length; all.indeterminate = ticked > 0 && ticked < list.length; }
}

// ---- keep songs off a device ----
const canSwitch = (r) => !builtIn(r) && r.status !== "problem" && (!!missing(r) || r.keep_off.length > 0);
async function setSync(list, on) {
  const wanted = (r) => (on ? [...r.keep_off, ...(r.undecided ? [missing(r)] : [])] : missing(r) && !r.keep_off.includes(missing(r)) ? [missing(r)] : []);
  const pairs = list.filter(canSwitch).flatMap((r) => wanted(r).map((d) => [r, d]));
  if (!pairs.length) return;
  const before = pairs.map(([r, d]) => [r.id, d, r.keep_off.includes(d) ? false : r.approved.includes(d) ? true : null]);
  const set = async (songs) => { take(await invoke("decide", { songs })); picked.clear(); draw(); };
  const what = pairs.length === 1 ? `“${song(pairs[0][0]).title}”` : count(pairs.length);
  try {
    await set(pairs.map(([r, d]) => [r.id, d, on]));
    toast(on ? `${what} will sync.` : `${what} won’t sync.`, () => set(before).catch((e) => toast(String(e))));
  } catch (e) { toast(String(e)); }
}
async function setAskFirst(on) {
  try {
    take(await invoke("ask_first", { on }));
    picked.clear();
    tab = on && rows.some((r) => r.undecided) ? "ask" : "all";
    draw();
    toast(on ? "Songs now wait in To decide until you approve them." : "Sync all now includes every song you haven’t set to Don’t sync.", () => setAskFirst(!on));
  } catch (e) { toast(String(e)); }
}

function showKeys() {
  const keys = [["/", "Search"], ["↑ ↓", "Move through songs"], ["Space", "Select a song"], ["Shift + click", "Select a range"],
    ["Ctrl + A", "Select all shown"], ["Ctrl + Enter", "Sync"], ["Delete", "Delete the selected songs"], ["Esc", "Clear the selection or search"]];
  show(el("h2", {}, "Keyboard shortcuts"), el("ul", { className: "keys" }, ...keys.map(([k, what]) => el("li", {}, el("span", { className: "grow" }, what), el("kbd", {}, k)))),
    el("div", { className: "row end" }, btn("Done", close, "main")));
}
document.addEventListener("keydown", (e) => {
  if ($("list").hidden || $("dialog").open || $("menu").matches(":popover-open")) return;
  const typing = e.target === $("search"), ctrl = e.ctrlKey || e.metaKey;
  const act = (job) => { e.preventDefault(); job(); };
  if ((e.key === "/" && !typing) || (ctrl && e.key === "f")) act(() => $("search").select());
  else if (ctrl && e.key === "Enter") act(() => $("sync").click());
  else if (e.key === "Escape") act(() => {
    if (picked.size) pick(chosen(), false);
    else { $("search").value = ""; draw(); }
  });
  else if (ctrl && e.key === "a" && !typing) act(() => pick(shown(), true));
  else if (e.key === "Delete" && !typing && picked.size) act(() => askDelete(chosen()));
  else if (e.key === "ArrowDown" || e.key === "ArrowUp") act(() => {
    const all = boxes(), at = all.indexOf(document.activeElement?.closest?.(".song")?.querySelector(".c-tick input"));
    const next = all[at < 0 ? 0 : at + (e.key === "ArrowDown" ? 1 : -1)];
    next?.focus({ preventScroll: true });
    next?.closest("tr").scrollIntoView({ block: "center" });
  });
});

// ---- sync ----
const WHY = { keptOff: "not syncing", different: "two versions", problem: "damaged" };
const confirmSync = (button, ids) => busy(button, async () => {
  const plan = await invoke("preview", { ids });
  const n = plan.copies.length;
  if (!n) return show(el("h2", {}, "Nothing to sync"), el("p", { className: "soft" }, "These songs are already where they should be, or are set not to sync."), el("div", { className: "row end" }, btn("Done", close, "main")));
  const to = (d) => plan.copies.filter((c) => c.to === d);
  const parts = ["frame", "pc"].filter((d) => to(d).length).map((d) => `${to(d).length} to your ${NAMES[d]}`);
  const size = plan.copies.reduce((sum, c) => sum + c.size, 0);
  const undecided = plan.skipped.filter(([, why]) => why === "undecided").length;
  const titles = new Map(rows.map((r) => [r.id, song(r).title]));
  const line = (title, more) => el("li", {}, el("span", { className: "grow" }, title), el("small", { className: "soft" }, more));
  show(el("h2", {}, `Sync ${count(n)}?`),
    el("p", {}, `${parts.join(", ")}. ${megabytes(size)} in all.`),
    ...plan.obstacles.map((why) => el("p", { className: "note" }, why)),
    undecided && el("p", {}, `${count(undecided)} still to decide won’t be copied.`),
    el("p", { className: "soft" }, "Nothing is replaced or deleted. Keep Beat Saber closed until it’s done."),
    el("details", {}, el("summary", {}, "Show songs"),
      el("ul", {}, ...plan.copies.map((c) => line(c.title, `to ${NAMES[c.to]}`)), ...plan.skipped.filter(([, why]) => why !== "undecided").map(([id, why]) => line(titles.get(id), `left alone: ${WHY[why]}`)))),
    el("div", { className: "row end" }, btn("Cancel", close),
      plan.obstacles.length ? btn("Check again", (e) => confirmSync(e.target, ids), "main") : btn("Sync", () => runSync(n), "main")));
  $("dialog-body").querySelector("button.main").focus(); // so Enter goes on
});
async function runSync(total) {
  running = true;
  const bar = el("progress", { max: total }); // no value yet: shows as busy
  const line = el("p", { className: "soft" }, "Starting…");
  const stop = btn("Stop after this song", () => { stop.disabled = true; invoke("stop"); });
  show(el("h2", {}, "Syncing…"), bar, line, el("div", { className: "row end" }, stop));
  const unlisten = await listen("progress", ({ payload }) => {
    bar.value = payload.done;
    line.textContent = `${payload.done + 1} of ${total}: ${payload.title}`;
  });
  let parts;
  try {
    const out = await invoke("run");
    parts = [el("h2", {}, out.stopped ? "Stopped early" : out.failed.length ? "Finished with problems" : "All done"), el("p", {}, `${count(out.copied)} synced.`)];
    if (out.failed.length) parts.push(el("ul", {}, ...out.failed.map(([title, why]) => el("li", {}, el("span", {}, el("b", {}, title), el("br"), el("small", { className: "soft" }, why))))));
    picked.clear();
    take(await invoke("snapshot"));
    draw();
  } catch (e) {
    parts = [el("h2", {}, "The sync stopped"), el("p", {}, String(e))];
  }
  unlisten();
  running = false;
  loadCovers();
  show(...parts, el("div", { className: "row end" }, btn("Done", close, "main")));
}

// ---- delete and restore ----
function askDelete(list) {
  const on = ["pc", "frame"].filter((d) => list.some((r) => r[d].length));
  const go = (devices) => async (event) => {
    await busy(event.target, async () => {
      take(await invoke("delete", { ids: list.map((r) => r.id), devices }));
      picked.clear();
      close();
      toast(`${list.length === 1 ? `“${song(list[0]).title}”` : count(list.length)} moved to Trash. To put back, open ••• and choose Trash.`);
    });
    draw();
  };
  show(el("h2", {}, list.length === 1 ? `Delete “${song(list[0]).title}”?` : `Delete ${count(list.length)}?`),
    el("p", {}, "You can put them back later from Trash."),
    list.some((r) => r.status === "both") ? el("p", { className: "soft" }, "Delete from just one, and Sync won’t copy it back there.") : null,
    list.some((r) => groupOf(r) === "look" && r.pc.length && r.frame.length) ? el("p", { className: "soft" }, "For a song that needs a look, delete the bad copy. Sync can then replace it with the other one.") : null,
    el("div", { className: "row end" }, btn("Cancel", close), ...on.map((d) => btn(`Delete from ${NAMES[d]}`, go([d]))),
      on.length === 2 ? btn("Delete from both", go(["pc", "frame"])) : null));
}
function showHeld() {
  const list = held.map(([device, h]) => {
    const back = btn("Put back", () => busy(back, async () => { take(await invoke("restore", { device, held: h.id })); draw(); showHeld(); }));
    return el("li", {}, el("span", { className: `pip ${device}` }),
      el("span", { className: "grow" }, h.title, el("br"), el("small", { className: "soft" }, `${NAMES[device]} · ${new Date(h.deleted_at * 1000).toLocaleString()}`)), back);
  });
  show(el("h2", {}, "Trash"),
    list.length ? el("ul", {}, ...list) : el("p", { className: "soft" }, "Nothing here."),
    list.length ? el("p", { className: "soft" }, "These still take up space on the device they came from.") : null,
    el("div", { className: "row end" }, list.length ? btn("Empty Trash…", askEmpty) : null, btn("Done", close, "main")));
}
function askEmpty() {
  const going = [...held];
  const here = new Set(rows.flatMap((r) => [...r.pc, ...r.frame]).filter((s) => !s.problem).map((s) => s.folder.toLowerCase()));
  const last = [...new Set(going.filter(([, h]) => !here.has(h.folder.toLowerCase())).map(([, h]) => h.title))];
  const erase = btn(`Erase ${going.length === 1 ? "it" : `all ${going.length}`}`, () => busy(erase, async () => {
    take(await invoke("erase", { songs: going.map(([device, h]) => [device, h.id]) }));
    close();
    draw();
    toast(`${going.length === 1 ? `“${going[0][1].title}”` : count(going.length)} erased.`);
  }));
  show(el("h2", {}, going.length === 1 ? `Erase “${going[0][1].title}” for good?` : `Erase ${count(going.length)} for good?`),
    el("p", {}, "This frees up space. You can’t undo it."),
    last.length ? el("p", { className: "warn" }, "There’s no other copy on your PC or Frame of:") : null,
    last.length ? el("ul", {}, ...last.map((t) => el("li", {}, t))) : null,
    el("div", { className: "row end" }, btn("Cancel", showHeld), erase));
}

$("dialog").addEventListener("cancel", (e) => { if (running) e.preventDefault(); });
$("search").oninput = draw;
$("scroll").onscroll = loadCovers;
addEventListener("resize", loadCovers);
$("sync").onclick = (e) => confirmSync(e.target, picked.size ? [...picked] : null).then(drawBar);
$("skip").onclick = () => setSync(chosen(), !chosen().some(canCopy));
$("approve").onclick = () => setSync(chosen().filter((r) => r.undecided), true);
$("ask-first").onclick = () => setAskFirst(!askFirst);
$("delete").onclick = () => askDelete(chosen());
$("clear").onclick = () => pick(chosen(), false);
$("open-keys").onclick = showKeys;
const rescan = () => load(() => invoke("rescan"), rescan);
$("rescan").onclick = rescan;
$("open-held").onclick = showHeld;
$("save-log").onclick = $("save-log-setup").onclick = (e) => busy(e.target, async () => {
  if (await invoke("save_log")) toast("Log saved. It has song titles in it, but no keys, account names or network addresses.");
});
$("to-setup").onclick = $("leave-demo").onclick = showSetup;
$("menu").addEventListener("click", () => $("menu").hidePopover());
$("menu").addEventListener("beforetoggle", () => {
  const at = $("more").getBoundingClientRect();
  $("menu").style.top = `${at.bottom}px`;
  $("menu").style.right = `${document.documentElement.clientWidth - at.right}px`;
});
$("try-demo").onclick = () => openSongs(true);
$("open").onclick = () => openSongs(false);
// Once set up, open on the songs.
invoke("setup").then((s) => (s.pc_folder && s.headset && s.frame_folder ? openSongs(false) : showSetup()), showSetup);
