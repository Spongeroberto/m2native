// Dumps the game's window tree (xUi::eDesktop and its children) on
// request, without screenshots. Append a label line to
// <tmp>/m2oracle-<pid>-guireq.txt; on the game's main thread (in its
// message pump or its quant step) the visible tree is written as one JSON
// line to <tmp>/m2oracle-<pid>-gui.jsonl:
//   {label, now, root: {cls, id, text, x, y, w, h, n, kids: [...]}}
// cls is the RTTI class, id the window id (the name in its .gui file),
// text the window text (eDialog::Text, the engine's std::string; raw bytes
// as latin1 when not UTF-8), x/y/w/h from Left/Top/Width/Height, n the
// child count. Hidden windows are listed as {id, hidden: true} only.
// Uses only ui.dll's exported getters (read-only).
'use strict';
const DIR = Process.getTmpDir ? Process.getTmpDir() : '.';
const ui = Process.getModuleByName('ui.dll');
const fn = (n, r, a) => new NativeFunction(ui.getExportByName(n), r, a, n.indexOf('@@S') > 0 ? 'mscdecl' : 'thiscall');
const deskGet = fn('?Get@eDesktop@xUi@@SAPAV12@XZ', 'pointer', []);
const childs = fn('?Childs@eDialog@xUi@@QAEAAV?$vector@PAVeDialog@xUi@@V?$allocator@PAVeDialog@xUi@@@std@@@std@@XZ', 'pointer', ['pointer']);
const idOf = fn('?Id@eDialog@xUi@@QBEABVstring@@XZ', 'pointer', ['pointer']);
const textOf = fn('?Text@eDialog@xUi@@QBEABVstring@@XZ', 'pointer', ['pointer']);
const visible = fn('?Visible@eDialog@xUi@@QBE_NXZ', 'uint8', ['pointer']);
const left = fn('?Left@eDialog@xUi@@QBEHXZ', 'int', ['pointer']);
const top = fn('?Top@eDialog@xUi@@QBEHXZ', 'int', ['pointer']);
const width = fn('?Width@eDialog@xUi@@QBEHXZ', 'int', ['pointer']);
const height = fn('?Height@eDialog@xUi@@QBEHXZ', 'int', ['pointer']);

// MSVC 8 std::string: buffer or pointer at +4, size +0x14, capacity +0x18.
function str(s) {
  try {
    const n = s.add(0x14).readU32();
    if (n === 0 || n > 4096) return n === 0 ? '' : null;
    const p = s.add(0x18).readU32() >= 16 ? s.add(4).readPointer() : s.add(4);
    const b = new Uint8Array(p.readByteArray(n));
    try { return p.readUtf8String(n); } catch (e) { return String.fromCharCode.apply(null, b); }
  } catch (e) { return null; }
}
function cls(w) {
  try { return w.readPointer().sub(4).readPointer().add(0xc).readPointer().add(8).readCString(); } catch (e) { return null; }
}
let nodes = 0;
function walk(w, depth) {
  if (++nodes > 20000 || depth > 40) return { trunc: true };
  const id = str(idOf(w));
  if (!visible(w)) return { id, hidden: true };
  const o = { cls: cls(w), id, text: str(textOf(w)), x: left(w), y: top(w), w: width(w), h: height(w) };
  const v = childs(w);
  const b = v.add(4).readPointer(), e = v.add(8).readPointer();
  const n = b.isNull() ? 0 : e.sub(b).toInt32() >> 2;
  o.n = n;
  if (n > 0 && n < 5000) {
    o.kids = [];
    for (let i = 0; i < n; i++) o.kids.push(walk(b.add(4 * i).readPointer(), depth + 1));
  }
  return o;
}
const out = new File(DIR + '/m2oracle-' + Process.id + '-gui.jsonl', 'a');
const reqPath = DIR + '/m2oracle-' + Process.id + '-guireq.txt';
const t0 = Date.now();
let seen = 0, pending = [];
setInterval(() => {
  let txt = '';
  try { txt = File.readAllText(reqPath); } catch (e) { return; }
  const lines = txt.split(/\r?\n/).filter((l) => l.length);
  for (; seen < lines.length; seen++) pending.push({ label: lines[seen], at: Date.now() });
  // Nothing on the main thread for 2 s (a pump this does not hook): dump
  // from here; the getters only read.
  if (pending.length && Date.now() - pending[0].at > 2000) service('timer');
}, 200);
let busy = false;
function service(via) {
  if (!pending.length || busy) return;
  busy = true;
  try {
    const { label } = pending.shift();
    nodes = 0;
    let root = null, err = null;
    try { root = walk(deskGet(), 0); } catch (e) { err = String(e); }
    out.write(JSON.stringify({ label, via: via || 'main', now: Date.now() - t0, nodes, err, root }) + '\n');
    out.flush();
  } finally { busy = false; }
}
const u32 = Process.getModuleByName('user32.dll');
for (const n of ['PeekMessageA', 'PeekMessageW']) {
  try { Interceptor.attach(u32.getExportByName(n), { onEnter() { service(); } }); } catch (e) {}
}
try {
  Interceptor.attach(Process.getModuleByName('scene.dll').getExportByName('?DeltaQuants@eQuantControl@xScene@@QAEXH@Z'), { onEnter() { service(); } });
} catch (e) {}
send({ gui_recorder: DIR + '/m2oracle-' + Process.id + '-gui.jsonl', requests: reqPath });
