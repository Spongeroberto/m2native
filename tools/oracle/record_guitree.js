// Dumps the game's own GUI tree (the GUI:: controls of the Game::Ui
// windows, not xUi) on request, for offline decoding. Append a label line
// to <tmp>/m2oracle-<pid>-gtreq.txt; one JSON line goes to
// <tmp>/m2oracle-<pid>-gtree.jsonl:
//   {label, now, roots: [{a, cls, name, kids: [...]}], raw: {addr: hex}}
// Layout seen in run 39504 [R]: a GUI control holds its name as an MSVC 8
// std::string at +4, its style at +0x20, its class name at +0x3c, its
// parent at +0x58 and its children as a std::vector<Control*> at +0x60.
// Roots are the controls named in ROOTS found from the window on top of the
// window stack (*(*(0xb43ce8+0x1c)+0x44), 0x787b10) by a pointer crawl.
// raw keeps the first 0x180 bytes of every text-bearing control (Label,
// ButtonWithText, Counter, Edit, ScrollText, ...) and 0x40 bytes behind
// each of its pointer fields, so text, bounds and visibility can be read
// later. Reads memory only.
'use strict';
const DIR = Process.getTmpDir();
const cls = (o) => { try { const vt = o.readPointer(); if (vt.compare(ptr(0x400000)) < 0 || vt.compare(ptr(0xb00000)) > 0) return null; return vt.sub(4).readPointer().add(0xc).readPointer().add(8).readCString(); } catch (e) { return null; } };
function sstr(p) {
  try {
    const n = p.add(0x14).readU32(), cap = p.add(0x18).readU32();
    if (n > cap || n > 400 || cap < 15) return null;
    return (cap >= 16 ? p.add(4).readPointer() : p.add(4)).readUtf8String(n);
  } catch (e) { return null; }
}
const hex = (p, n) => { try { return Array.from(new Uint8Array(p.readByteArray(n))).map((b) => (b < 16 ? '0' : '') + b.toString(16)).join(''); } catch (e) { return null; } };
const TEXTY = /Label@GUI|Button|Counter@GUI|Edit@GUI|ScrollText@GUI|TaggedText|ProgressBar@GUI/;
function kids(o) {
  try {
    const b = o.add(0x60).readPointer(), e = o.add(0x64).readPointer();
    const n = e.sub(b).toInt32() >> 2;
    if (b.isNull() || n <= 0 || n > 3000) return [];
    const r = []; for (let i = 0; i < n; i++) r.push(b.add(4 * i).readPointer()); return r;
  } catch (e) { return []; }
}
function dump(label) {
  const top = ptr(0xb43ce8).add(0x1c).readPointer().add(0x44).readPointer();
  // Crawl from the top window to GUI:: controls without a GUI parent.
  const roots = new Map(), seen = new Set(), q = [[top, 0]];
  while (q.length && seen.size < 4000) {
    const [o, d] = q.shift();
    if (seen.has(o.toString())) continue; seen.add(o.toString());
    for (let off = 4; off < 0x300; off += 4) {
      let v; try { v = o.add(off).readPointer(); } catch (e) { break; }
      const c = cls(v);
      if (!c) continue;
      if (/@GUI@@$/.test(c)) {
        // climb to the root
        let r = v; for (let i = 0; i < 40; i++) { const p = r.add(0x58).readPointer(); const pc = cls(p); if (!pc || !/@GUI@@$/.test(pc)) break; r = p; }
        roots.set(r.toString(), r);
      } else if (d < 3 && /@Ui@Game@@$/.test(c)) q.push([v, d + 1]);
    }
  }
  const raw = {}; let nodes = 0;
  function walk(o, d) {
    nodes++;
    const c = cls(o);
    const n = { a: o.toString(), cls: c ? c.replace(/^\.\?AV|@@$/g, '') : null, name: sstr(o.add(4)) };
    if (c && TEXTY.test(c)) {
      const r = { self: hex(o, 0x180), ptrs: {} };
      for (let off = 0; off < 0x180; off += 4) { const v = o.add(off).readPointer(); if (v.compare(ptr(0x1000000)) > 0 && v.compare(ptr(0x7fff0000)) < 0) { const h = hex(v, 0x40); if (h) r.ptrs[off] = h; } }
      raw[n.a] = r;
    } else raw[n.a] = { self: hex(o, 0xa0) };
    if (d < 40 && nodes < 8000) { const k = kids(o); if (k.length) n.kids = k.map((x) => walk(x, d + 1)); }
    return n;
  }
  // `label roots=0x..,0x..` adds roots found earlier (e.g. by a full
  // crawl): GAME_WINDOW is not reached through the top window's fields.
  const m = /\sroots=(\S+)/.exec(label);
  if (m) for (const x of m[1].split(',')) roots.set(ptr(x).toString(), ptr(x));
  const out = [...roots.values()].map((r) => walk(r, 0));
  const f = new File(DIR + '/m2oracle-' + Process.id + '-gtree.jsonl', 'a');
  f.write(JSON.stringify({ label, now: Date.now(), top: cls(top), nodes, roots: out, raw }) + '\n'); f.close();
  return nodes;
}
const req = DIR + '/m2oracle-' + Process.id + '-gtreq.txt';
let seenReq = 0;
setInterval(() => {
  let t = ''; try { t = File.readAllText(req); } catch (e) { return; }
  const L = t.split(/\r?\n/).filter((x) => x);
  for (; seenReq < L.length; seenReq++) { try { send({ gtree: L[seenReq], nodes: dump(L[seenReq]) }); } catch (e) { send({ gtree_err: String(e) }); } }
}, 300);
send({ gtree_recorder: req });
