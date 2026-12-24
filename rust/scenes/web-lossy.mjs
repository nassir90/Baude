// Drives Baude for the Web for web-lossy.sh: signs in, writes a message whose answer's lost, and says what the person
// sees as it changes: what's in the box, how often the message is shown, and what's said under it.
import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";

const [chrome, port, profile, out, name] = process.argv.slice(2);
const WORDS = "Buy oat milk", BEHIND = "And bread";
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const browser = spawn(chrome, ["--headless", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--window-size=1250,760",
    "--hide-scrollbars", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
const fail = (why) => { console.log(`web ${name} FAILED: ${why}`); browser.kill(); process.exit(1); };
const devtools = await new Promise((done) => {
    let said = "";
    browser.stderr.on("data", (d) => { said += d; const at = /listening on ws:\/\/([^/]+)/.exec(said); if (at) done(at[1]); });
});
const page = (await (await fetch(`http://${devtools}/json`)).json()).find((t) => t.type === "page");
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((done) => { socket.onopen = done; });
let next = 0;
const waiting = new Map();
socket.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (m.id) { waiting.get(m.id)(m); waiting.delete(m.id); }
    if (m.method === "Runtime.exceptionThrown") console.log("page:", m.params.exceptionDetails.exception?.description?.split("\n")[0]);
};
const call = (method, params = {}) => new Promise((done) => { waiting.set(++next, done); socket.send(JSON.stringify({ id: next, method, params })); });
const run = async (js) => {
    const { result } = await call("Runtime.evaluate", { expression: js, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? "threw");
    return result.result.value;
};
const till = async (what, js, ms = 15000) => {
    for (const end = Date.now() + ms; Date.now() < end; await wait(50)) if (await run(js).catch(() => false)) return;
    await shot("failed");
    fail(`no ${what}`);
};
const shot = async (as) => writeFileSync(`${out}/web-${name}-${as}.png`, Buffer.from((await call("Page.captureScreenshot")).result.data, "base64"));
const click = (js) => run(`(${js}).click()`);
// (typed as a person does: the field's own input events)
const write = async (words) => {
    await run(`document.querySelector(".composer textarea").focus()`);
    await call("Input.insertText", { text: words });
    await click(`document.querySelector(".composer .send")`);
};
const look = () => run(`(() => {
    const times = (words) => [...document.querySelectorAll(".user-bubble")].filter((b) => b.textContent.trim() === words).length;
    const note = document.querySelector(".composer-note:not([hidden])");
    return JSON.stringify({ box: document.querySelector(".composer textarea")?.value ?? null, shown: times("${WORDS}"), behind: times("${BEHIND}"),
        under: document.querySelector(".unconfirmed")?.textContent ?? null, error: note?.textContent ?? null });
})()`);

await call("Runtime.enable");
await call("Page.enable");
await call("Page.navigate", { url: `http://127.0.0.1:${port}/` });
await till("sign-in", `document.querySelectorAll("input").length >= 2`);
for (const [n, words] of [[0, "ada"], [1, "opensesame"]]) {
    await run(`document.querySelectorAll("input")[${n}].focus()`);
    await call("Input.insertText", { text: words });
}
await click(`document.querySelector("form button[type=submit]")`);
const row = (title) => `[...document.querySelectorAll("button, a, [role=button], [role=option], li")].filter((b) => b.textContent.includes("${title}")).at(-1)`;
if (name === "ask") {
    await till("the Inbox", `!!${row("Inbox")}`);
    await click(row("Inbox"));
    await till("an ask", `!!document.querySelector(".ask-title .link-button")`);
    await click(`document.querySelector(".ask-title .link-button")`);
    await till("its box", `!!document.querySelector(".ask-page .composer textarea")`);
} else {
    await till("the chat", `!!${row("Login bug")}`);
    await click(row("Login bug"));
    await till("what's in it", `document.querySelectorAll(".user-bubble").length > 0`);
}
await wait(500);
await write(WORDS);
const sent = Date.now();
let last = "", away = false;
while (Date.now() - sent < 14000) {
    const now = await look();
    if (now !== last) console.log(`${Date.now() - sent} ms: ${now}`);
    last = now;
    const { under, error } = JSON.parse(now);
    if ((under || error) && !away) {
        away = true;
        await wait(300);
        await shot("away");
        if (name === "reload") {
            await write(BEHIND);
            await wait(300);
            await call("Page.reload");
            await till("the page again", `!!document.querySelector(".composer textarea")`);
        }
        if (name === "cancel") await click(`document.querySelector(".unconfirmed button")`);
    }
    await wait(50);
}
await shot("after");
const { box, shown, behind, under, error } = JSON.parse(last);
const wanted = { chat: ["", 1, 0], ask: [null, 0, 0], reload: ["", 1, 1], cancel: [WORDS, 0, 0] }[name];
const got = [box, shown, behind];
console.log(`web ${name} ${away && !under && !error && JSON.stringify(got) === JSON.stringify(wanted) ? "passed" : `FAILED: ${JSON.stringify(got)}, not ${JSON.stringify(wanted)}`}`);
browser.kill();
process.exit(0);
