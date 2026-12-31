// Clicks through the app in headless Chromium, with made-up songs. Usage: node check.mjs <output folder>
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import assert from "node:assert/strict";

const out = process.argv[2];
const temp = mkdtempSync(join(tmpdir(), "mapmule-ui-"));
const root = join(import.meta.dirname, "../..");
const line = (stream, test) => new Promise((ok, no) => {
  let text = "";
  stream.on("data", (d) => { text += d; const m = text.match(test); if (m) ok(m[0]); });
  setTimeout(() => no(new Error("no start: " + text)), 20000).unref();
});
const server = spawn(join(root, "target/debug/examples/ui_server"), [join(temp, "data")]);
const chrome = spawn("chromium", ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${join(temp, "chrome")}`, "--window-size=1080,760", "about:blank"]);
try {
  const [url, devtools] = await Promise.all([line(server.stdout, /http:\S+/), line(chrome.stderr, /ws:\S+/)]);
  const pages = await (await fetch(`http://${new URL(devtools).host}/json`)).json();
  const ws = new WebSocket(pages.find((p) => p.type === "page").webSocketDebuggerUrl);
  await new Promise((ok) => (ws.onopen = ok));
  let n = 0;
  const waiting = new Map(), errors = [];
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (m.id) waiting.get(m.id)(m);
    if (m.method === "Runtime.exceptionThrown") errors.push(m.params.exceptionDetails.exception?.description);
    if (m.method === "Log.entryAdded" && m.params.entry.level === "error" && !m.params.entry.url?.endsWith("favicon.ico")) errors.push(m.params.entry.text);
  };
  const send = (method, params = {}) => new Promise((ok) => { waiting.set(++n, ok); ws.send(JSON.stringify({ id: n, method, params })); });
  const js = async (expression) => {
    const { result } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description);
    return result.result.value;
  };
  const until = async (test) => { for (let i = 0; i < 100; i++) { if (await js(test)) return; await new Promise((r) => setTimeout(r, 50)); } throw new Error("never true: " + test); };
  const click = (text, where = "body") => js(`(() => { const b = [...document.querySelectorAll(${JSON.stringify(where + " button")})].find((b) => b.checkVisibility() && b.textContent.startsWith(${JSON.stringify(text)})); if (!b || b.disabled) throw new Error("cannot click ${text}"); b.click(); })()`);
  const shot = async (name) => writeFileSync(join(out, name + ".png"), Buffer.from((await send("Page.captureScreenshot")).result.data, "base64"));
  const text = (sel) => js(`document.querySelector(${JSON.stringify(sel)}).innerText`);
  const inRow = (title) => `[...document.querySelectorAll(".song")].find((r) => r.textContent.includes(${JSON.stringify(title)}))`;
  const group = (title) => js(`(() => { let r = ${inRow(title)}; while (r && !r.classList.contains("group")) r = r.previousElementSibling; return r.querySelector("th").firstChild.textContent; })()`);
  const tick = (title, shift = false) => js(`${inRow(title)}.querySelector(".c-title").dispatchEvent(new MouseEvent("click", { bubbles: true, shiftKey: ${shift} }))`);
  const inSong = (title, label) => js(`[...${inRow(title)}.querySelectorAll("button")].find((b) => b.textContent === ${JSON.stringify(label)}).click()`);
  const key = async (k, code, modifiers = 0) => { for (const type of ["keyDown", "keyUp"]) await send("Input.dispatchKeyEvent", { type, key: k, code: code ?? k, modifiers, windowsVirtualKeyCode: { Enter: 13, " ": 32, Delete: 46, Escape: 27, ArrowDown: 40, a: 65, "/": 191 }[k], text: { " ": " ", Enter: "\r" }[k] }); };
  const ready = (n) => until(`document.querySelectorAll(".song").length === ${n} && document.querySelector("#empty").hidden && !document.querySelector("#rescan").disabled`);

  await send("Runtime.enable"); await send("Log.enable"); await send("Page.enable");
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] });
  await send("Page.navigate", { url });
  await until(`document.querySelector(".choice")`);
  await click("Find my headset"); await until(`document.querySelectorAll("#step-pair .choice").length`);
  await shot("1-setup");
  await click("Pair with frame"); await until(`document.querySelector("#toast").innerText.includes("Pair new host")`);

  await click("Try it with made-up songs"); await ready(12);
  // A new user gets the plain list. Asking first is in the menu, and can be left from the list.
  assert.equal(await text("#sync"), "Sync all 8"); assert.match(await text("#tabs"), /Only on PC 4\s+Only on Frame 4/); assert.doesNotMatch(await text("#tabs"), /To decide|Approved/);
  await until(`document.querySelectorAll(".song canvas").length >= 7`);
  await new Promise((r) => setTimeout(r, 6500)); // the message at the bottom goes away
  await shot("0-default"); // docs/screenshot.png
  await click("•••"); await click("Ask before syncing"); await until(`document.querySelector("#sync").disabled`);
  assert.equal(await js(`document.querySelector("#sync").disabled`), true); assert.match(await text("#rows"), /Sync all copies only the songs you approve/);
  assert.match(await text("#tabs"), /All 12\s+Needs a look 2\s+To decide 8\s+Approved 0\s+Not syncing 0\s+On both 2/);
  assert.doesNotMatch(await text("#tabs"), /Only on/);
  await shot("1-first-run");
  await click("Approve all 8"); await until(`document.querySelector("#sync").innerText === "Sync all 8"`);
  assert.equal(await group("Copper Sky"), "Approved"); assert.match(await text("#tabs"), /To decide 0\s+Approved 8/);
  assert.equal(await js(`${inRow("Copper Sky")}.querySelector("i.frame").classList.contains("gets") && ${inRow("Slow Comet")}.querySelector("i.pc").classList.contains("gets")`), true, "outlines show where approved songs go");
  await click("Undo"); await until(`document.querySelector("#sync").disabled`);
  await click("Stop asking"); await until(`document.querySelector("#sync").innerText === "Sync all 8"`);
  assert.match(await text("#tabs"), /All 12\s+Needs a look 2\s+Only on PC 4\s+Only on Frame 4\s+Not syncing 0\s+On both 2/);
  assert.equal(await text("#sync"), "Sync all 8");
  assert.equal(await js(`[...document.querySelectorAll(".song .c-do")].every((c) => c.scrollWidth <= c.clientWidth)`), true, "row buttons fit");
  const onScreen = `[...document.querySelectorAll(".song")].filter((r) => r.getBoundingClientRect().top < innerHeight)`;
  await until(`${onScreen}.every((r) => r.querySelector("canvas") || r.textContent.includes("Loud Neighbours"))`); // that one has no cover
  assert.equal(await js(`document.documentElement.scrollHeight <= innerHeight`), true, "only the list scrolls");
  await shot("2-home");

  // One click on a row's own button, and undo.
  await inSong("Copper Sky", "Don’t sync"); await until(`document.querySelector("#sync").innerText === "Sync all 7"`);
  assert.equal(await group("Copper Sky"), "Not syncing");
  await click("Undo"); await until(`document.querySelector("#sync").innerText === "Sync all 8"`);
  await inSong("Copper Sky", "Don’t sync"); await until(`document.querySelector("#sync").innerText === "Sync all 7"`);

  // A range, then the checkbox itself.
  await tick("Borrowed Thunder"); await tick("Kitchen Disco", true);
  assert.match(await text("#state"), /3 selected/); assert.equal(await text("#sync"), "Sync 3");
  await shot("3-selected");
  await js(`${inRow("Glass Harbour")}.querySelector("input").click()`); await new Promise((r) => setTimeout(r, 30));
  assert.equal(await js(`${inRow("Glass Harbour")}.querySelector("input").checked`), false, "the tick follows the selection");
  assert.match(await text("#state"), /2 selected/);
  await key("Escape"); assert.equal(await text("#sync"), "Sync all 7");

  // Keys: move, tick, sync.
  await js(`document.activeElement.blur()`);
  await key("ArrowDown"); await key("ArrowDown"); await key("ArrowDown"); await key(" ", "Space"); await new Promise((r) => setTimeout(r, 30));
  assert.match(await text("#state"), /1 selected/);
  assert.equal(await js(`document.querySelector(".song.on input").checked`), true);
  await key("Escape");
  await key("a", "KeyA", 2); assert.match(await text("#state"), /12 selected/); await key("Escape");
  await key("/", "Slash"); assert.equal(await js(`document.activeElement.id`), "search");

  // Skip several at once.
  await js(`document.activeElement.blur()`);
  await tick("Loud Neighbours"); await js(`document.querySelector("#skip").click()`); await until(`document.querySelector("#sync").innerText === "Sync all 6"`);
  assert.equal(await group("Loud Neighbours"), "Not syncing");

  // Something in the way: say so, and offer to check again instead of syncing.
  await js(`window.realFetch = fetch; window.fetch = async (...a) => { const r = await realFetch(...a); if (!a[1].body.includes('"preview"')) return r;
    const v = await r.json(); v.ok.obstacles = ["Beat Saber is running on your Frame. Close it first."]; return { json: async () => v }; }; 0`);
  await click("Sync all"); await until(`document.querySelector("dialog").open`); await shot("9-obstacle");
  assert.equal(await js(`document.querySelector("dialog button.main").textContent`), "Check again");
  await js(`window.fetch = realFetch; 0`); await click("Check again", "dialog"); await until(`document.querySelector("dialog button.main").textContent === "Sync"`);
  await click("Cancel", "dialog"); await js(`document.activeElement.blur()`);

  await key("Enter", "Enter", 2); await until(`document.querySelector("dialog").open`);
  assert.match(await text("#dialog-body"), /Sync 6 songs\?\s+2 to your Frame, 4 to your PC/);
  await js(`document.querySelector("dialog details").open = true`);
  assert.match(await text("#dialog-body"), /Copper Sky\s+left alone: not syncing/);
  await shot("4-confirm");
  await key("Enter"); await until(`document.querySelector("#dialog-body").innerText.includes("All done")`);
  assert.match(await text("#dialog-body"), /6 songs synced/);
  await click("Done", "dialog");
  assert.equal(await text("#state"), "All synced");

  // Resolve two versions: delete one, and Sync offers the other.
  await inSong("Orbit Again", "Delete"); await until(`document.querySelector("dialog").open`);
  await click("Delete from Frame", "dialog"); await until(`!document.querySelector("dialog").open`);
  assert.equal(await group("Orbit Again"), "Only on PC");
  await click("•••"); await click("Trash (1)"); await click("Put back", "dialog"); await until(`document.querySelector("#dialog-body").innerText.includes("Nothing here")`);
  await click("Done", "dialog"); assert.equal(await group("Orbit Again"), "Needs a look");

  // Delete two at once, then put them back.
  await tick("Slow Comet"); await tick("Two Left Feet"); await key("Delete"); await until(`document.querySelector("dialog").open`);
  await shot("5-delete");
  await click("Delete from Frame", "dialog"); await until(`!document.querySelector("dialog").open`);
  assert.equal(await group("Slow Comet"), "Not syncing"); assert.equal(await group("Two Left Feet"), "Not syncing");
  await click("•••"); await until(`document.querySelector("#menu").matches(":popover-open")`);
  await click("Trash (2)"); await until(`document.querySelector("dialog").open`); await shot("6-deleted");
  // Emptying asks first, and can be left.
  await click("Empty Trash…", "dialog"); assert.match(await text("#dialog-body"), /Erase 2 songs for good\?/); await shot("6-empty");
  await click("Cancel", "dialog"); await until(`document.querySelector("#dialog-body h2").textContent === "Trash"`);
  assert.equal(await js(`document.querySelectorAll("#dialog-body li").length`), 2);
  await click("Put back", "dialog"); await until(`document.querySelectorAll("#dialog-body li").length === 1`);
  await click("Put back", "dialog"); await until(`document.querySelector("#dialog-body").innerText.includes("Nothing here")`);
  await click("Done", "dialog");
  assert.equal(await group("Slow Comet"), "On both");
  await click("•••"); await click("Save a log…"); await until(`document.querySelector("#toast").innerText.startsWith("Log saved")`); await shot("10-log-saved");
  await click("•••"); await click("Keyboard shortcuts"); await shot("7-keys"); await click("Done", "dialog");
  await click("•••"); await click("Check for changes"); await ready(12);

  await click("Not syncing"); assert.equal(await js(`document.querySelectorAll(".song").length`), 2);
  await click("All"); await click("Size");
  assert.equal(await js(`document.querySelector("th[aria-sort]").getAttribute("aria-sort")`), "descending");
  await js(`document.querySelector("#search").value = "offcuts"; document.querySelector("#search").oninput()`);
  assert.equal(await js(`document.querySelectorAll(".song").length`), 3);
  await js(`document.querySelector("#search").value = ""; document.querySelector("#search").oninput()`);
  assert.doesNotMatch(await text("#list"), /null|undefined|NaN/);
  await tick("Midnight Tram"); await tick("Copper Sky");
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "light" }] });
  await send("Emulation.setDeviceMetricsOverride", { width: 720, height: 520, deviceScaleFactor: 1, mobile: false });
  await new Promise((r) => setTimeout(r, 6500)); // the message at the bottom goes away
  await shot("8-light-small");
  assert.equal(await js(`document.documentElement.scrollWidth <= innerWidth && document.querySelector("#scroll").scrollWidth <= document.querySelector("#scroll").clientWidth`), true, "fits the smallest window");
  assert.equal(await js(`document.querySelector(".song").lastElementChild.getBoundingClientRect().right >= document.querySelector("#scroll").clientWidth - 1`), true, "rows fill the width");
  // Ask first: songs wait until they are approved.
  await click("Leave demo"); await click("Try it with made-up songs"); await ready(12);
  await click("•••"); await click("Ask before syncing"); await until(`document.querySelector("#sync").disabled`);
  await click("To decide"); await until(`document.querySelector("#tabs [aria-pressed=true]").textContent.startsWith("To decide")`);
  await shot("11-to-decide-small");
  assert.equal(await js(`document.querySelector("#sync").disabled`), true); assert.match(await text("#state"), /Nothing approved/);
  assert.equal(await js(`[...document.querySelectorAll(".song .c-do, #tabs")].every((c) => c.scrollWidth <= c.clientWidth)`), true, "answers and tabs fit the smallest window");
  await send("Emulation.clearDeviceMetricsOverride"); await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] });
  await inSong("Copper Sky", "Approve"); await until(`document.querySelector("#sync").innerText === "Sync all 1"`);
  await click("Undo"); await until(`document.querySelector("#sync").disabled`);
  await inSong("Copper Sky", "Approve"); await until(`document.querySelector("#sync").innerText === "Sync all 1"`);
  await inSong("Slow Comet", "Don’t sync"); await until(`document.querySelectorAll(".song").length === 6`);
  await click("Undo"); await until(`document.querySelectorAll(".song").length === 7`);
  await tick("Kitchen Disco"); await tick("Glass Harbour"); assert.equal(await text("#sync"), "Sync 2");
  await click("All"); await shot("12-approve"); await click("Approve", ".bar"); await until(`document.querySelector("#sync").innerText === "Sync all 3"`);
  await click("Sync all"); await until(`document.querySelector("dialog").open`);
  assert.match(await text("#dialog-body"), /Sync 3 songs\?[^]*5 songs still to decide won’t be copied/); await shot("13-confirm-ask");
  await click("Cancel", "dialog");
  await click("•••"); await shot("14-menu"); await click("Ask before syncing"); await until(`document.querySelector("#sync").innerText === "Sync all 8"`);

  // Erase for good: a song still on the other device gets no warning, an only copy does.
  await click("Leave demo"); await click("Try it with made-up songs"); await ready(12);
  await inSong("Paper Lanterns", "Delete"); await until(`document.querySelector("dialog").open`);
  await click("Delete from Frame", "dialog"); await until(`!document.querySelector("dialog").open`);
  await click("•••"); await click("Trash (1)"); await click("Empty Trash…", "dialog");
  assert.match(await text("#dialog-body"), /Erase “Paper Lanterns” for good\?/); assert.doesNotMatch(await text("#dialog-body"), /no other copy/);
  await click("Cancel", "dialog"); await click("Done", "dialog");
  await inSong("Paper Lanterns", "Delete"); await until(`document.querySelector("dialog").open`);
  await click("Delete from PC", "dialog"); await until(`!document.querySelector("dialog").open`);
  await click("•••"); await click("Trash (2)"); await click("Empty Trash…", "dialog");
  assert.match(await text("#dialog-body"), /Erase 2 songs for good\?[^]*no other copy on your PC or Frame of:\s+Paper Lanterns/); await shot("15-erase");
  await click("Erase all 2", "dialog"); await until(`!document.querySelector("dialog").open`);
  assert.equal(await js(`document.querySelector("#open-held").textContent`), "Trash");
  assert.equal(await js(`document.querySelectorAll(".song").length`), 11);

  // A big library: every row's cover is asked for only when it is on screen.
  const big = await js(`(async () => { const keep = rows, had = covers.size; let asked = 0; const real = window.fetch;
    window.fetch = (url, o) => { if (!o.body.includes('"cover"')) return real(url, o);
      if (asked++ === 1) return Promise.reject(new Error("one bad picture"));
      const call = JSON.parse(o.body); call.args.id = keep[call.args.id.slice(3) % keep.length].id; return real(url, { ...o, body: JSON.stringify(call) }); };
    rows = Array.from({ length: 500 }, (_, i) => ({ ...keep[i % keep.length], id: "big" + i })); picked.clear();
    const start = performance.now(); draw(); document.body.offsetHeight; const ms = Math.round(performance.now() - start);
    await new Promise((r) => setTimeout(r, 500)); window.fetch = real; const count = asked, left = [...document.querySelectorAll(".song")].filter((n) => n.getBoundingClientRect().top < innerHeight && !covers.has(n.dataset.id)).length; rows = keep; draw(); return { ms, count, left }; })()`);
  console.log("500 songs:", big);
  assert.ok(big.ms < 300 && big.count > 2 && big.count < 40 && big.left === 0, "a big library stays quick");
  await click("Leave demo"); await until(`!document.querySelector("#setup").hidden`);
  assert.deepEqual(errors, []);
  console.log("UI check passed");
  ws.close();
} finally {
  server.kill(); chrome.kill();
  await new Promise((r) => (chrome.exitCode === null && chrome.signalCode === null ? chrome.once("exit", r) : r()));
  rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
