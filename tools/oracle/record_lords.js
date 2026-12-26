// Record the lords: what a campaign mission's end keeps and what a summon
// in the Hall of Lords pays and puts where. Only reads memory.
//
// Hooks [O, REA decompile]:
//   0x62e1c0  mission-end commit (re-captures the living lords through
//             0x71f6e0, then the selected hero under the mission's name)
//   0x71f6e0  capture of one lord
//   0x4d9940  a lord's price (level, hire price). It returns in ST0, which
//             Frida's context does not hold: SummonSelectedLord stores it
//             at 0x5c0612 (FSTP [ESP+0x34]), so 0x5c0616 reads it there;
//             it pays its negation through the treasury's vfunc +0x10 at
//             0x5c0645 (too short for Frida to hook) [O, REA instructions]
//   0x4d9a00  the affordability check
//   0x5c0400  SummonSelectedLord
//   0x4da040  the lord's spawn: the hall (ecx) position and axes on enter;
//             the first unit updated (0x4ebb90) that was not seen before
//             it is the lord, logged with its position and axes as `lord`
//
// Writes <tmp>/m2oracle-<pid>-lords.jsonl:
//   {ev, t, ret, ecx, args:[...], ...}
'use strict';
const dir = Process.getTmpDir ? Process.getTmpDir() : '.';
const out = new File(dir + '/m2oracle-' + Process.id + '-lords.jsonl', 'w');
const log = (o) => { out.write(JSON.stringify(o) + '\n'); out.flush(); };
const sc = Process.getModuleByName('scene.dll');
let qc = null;
const now = () => { try { return qc ? qc.add(0x40).readU32() : -1; } catch (e) { return -1; } };
Interceptor.attach(sc.getExportByName('?NextQuant@eQuantControl@xScene@@QAEXXZ'), { onEnter() { qc = this.context.ecx; } });
function stdString(s) {
  try { return (s.add(0x18).readU32() >= 16 ? s.add(4).readPointer() : s.add(4)).readCString(); } catch (e) { return null; }
}
const nameOf = (e) => { try { return e.isNull() ? null : stdString(e.add(0x84)); } catch (x) { return null; } };
const pos = (e) => { try { return [e.add(0x54).readFloat(), e.add(0x58).readFloat(), e.add(0x5c).readFloat()]; } catch (x) { return null; } };
const words = (sp, n) => { const a = []; for (let i = 1; i <= n; i++) { try { a.push(sp.add(4 * i).readU32()); } catch (e) { a.push(null); } } return a; };
const hex = (p) => p.toString();
for (const [va, ev, n] of [[0x62e1c0, 'commit', 4], [0x71f6e0, 'capture', 4], [0x4d9940, 'price', 4], [0x4d9a00, 'afford', 4], [0x5c0400, 'summon', 4], [0x4da040, 'spawn', 6]]) {
  Interceptor.attach(ptr(va), {
    onEnter() {
      this.ecx = this.context.ecx;
      this.args = words(this.context.esp, n);
      this.ret = hex(this.returnAddress);
      const r = { ev, ph: 'in', t: now(), ret: this.ret, ecx: hex(this.ecx), args: this.args };
      if (ev === 'capture') {
        // a unit pointer among the arguments: name and level field guesses
        r.names = this.args.map((a) => (a && a > 0x10000 ? nameOf(ptr(a)) : null));
      }
      log(r);
    },
    onLeave(rv) {
      const r = { ev, ph: 'out', t: now(), ret: this.ret, eax: hex(rv) };
      if (ev === 'spawn' || ev === 'summon') {
        const e = ptr(rv);
        if (!e.isNull() && rv.toUInt32() > 0x10000) {
          r.name = nameOf(e);
          r.pos = pos(e);
          try { r.fwd = [e.add(0x30).readFloat(), e.add(0x34).readFloat()]; } catch (x) { }
        }
      }
      if (ev === 'afford') r.al = rv.toUInt32() & 0xff;
      log(r);
    },
  });
}
// The price as SummonSelectedLord keeps it, and what it pays.
Interceptor.attach(ptr(0x5c0616), { onEnter() { log({ ev: 'price_st0', t: now(), price: this.context.esp.add(0x34).readFloat() }); } });
// The new lord: units seen updating before the spawn, and the first unseen
// one after it.
const seen = new Set();
let waitLord = 0;
const axes = (e) => { const f = (k) => e.add(k).readFloat(); return { pos: pos(e), m30: [f(0x30), f(0x34), f(0x38)], m3c: [f(0x3c), f(0x40), f(0x44)], m48: [f(0x48), f(0x4c), f(0x50)], m24: [f(0x24), f(0x28), f(0x2c)] }; };
Interceptor.attach(ptr(0x4ebb90), {
  onEnter() {
    let e; try { e = this.context.ecx.add(0x14).readPointer(); } catch (x) { return; }
    const k = e.toString();
    if (waitLord && !seen.has(k)) { waitLord = 0; try { log(Object.assign({ ev: 'lord', t: now(), e: k, name: nameOf(e) }, axes(e))); } catch (x) { } }
    seen.add(k);
  },
});
Interceptor.attach(ptr(0x4da040), {
  onEnter() { try { log(Object.assign({ ev: 'hall', t: now(), e: hex(this.context.ecx), name: nameOf(this.context.ecx) }, axes(this.context.ecx))); } catch (x) { } },
  onLeave() { waitLord = 1; },
});
// Who the commit captures and what each capture leaves in the record, and
// where a lord's exp comes from [O, REA: 0x62e1c0's loop over the player
// kingdom's units, 0x71f6e0 copying the level extender's +0x1c/+0x24 into
// record +0x60/+0x64]:
//   0x4d9ed0  the summoned lord's creation (eSpawn + eEntity::Spawn): `made`
//   0x61a3f0  a preview unit made from a record by the lord windows (eSpawn,
//             no Spawn): `made` with kind preview and the caller
//   0x56a460  the level extender's add-exp (thiscall, float): `exp` for a
//             tracked unit's extender, with its caller
//   0x71f6e0  capture: the unit, its kind and exp in; record level/exp out
const LEVEL_IDX = ptr(0xa12a0c);
function extOf(e) {
  try {
    const t = e.add(0xa0).readPointer(); if (t.isNull()) return ptr(0);
    const b = t.add(0x14).readPointer(), end = t.add(0x18).readPointer(); const i = LEVEL_IDX.readU32();
    if (b.isNull() || i >= end.sub(b).toInt32() >> 2) return ptr(0);
    return b.add(4 * i).readPointer();
  } catch (x) { return ptr(0); }
}
const tracked = new Map(); // level extender -> {e, kind}
const kindOf = (e) => { for (const [, v] of tracked) if (v.e === e) return v.kind; return 'other'; };
const levelOf = (x) => { try { return x.isNull() ? null : [x.add(0x1c).readS32(), x.add(0x24).readFloat()]; } catch (y) { return null; } };
for (const [va, kind] of [[0x4d9ed0, 'lord'], [0x61a3f0, 'preview']]) {
  Interceptor.attach(ptr(va), {
    onEnter() { this.ret = hex(this.returnAddress); },
    onLeave(rv) {
      if (rv.isNull()) return;
      const x = extOf(rv); tracked.set(x.toString(), { e: rv.toString(), kind });
      log({ ev: 'made', kind, t: now(), ret: this.ret, e: rv.toString(), name: nameOf(rv), ext: x.toString(), level: levelOf(x) });
    },
  });
}
Interceptor.attach(ptr(0x56a460), {
  onEnter() {
    const k = this.context.ecx.toString(); const v = tracked.get(k); if (!v) return;
    log({ ev: 'exp', t: now(), kind: v.kind, e: v.e, ret: hex(this.returnAddress), add: this.context.esp.add(4).readFloat(), before: levelOf(this.context.ecx) });
  },
});
Interceptor.attach(ptr(0x71f6e0), {
  onEnter() { const e = this.context.esp.add(4).readPointer(); this.rec = this.context.ecx; log({ ev: 'cap', ph: 'in', t: now(), e: e.toString(), kind: kindOf(e.toString()), name: nameOf(e), level: levelOf(extOf(e)) }); },
  onLeave() { try { log({ ev: 'cap', ph: 'out', t: now(), rec: [this.rec.add(0x60).readS32(), this.rec.add(0x64).readFloat()] }); } catch (x) { } },
});
log({ ev: 'loaded', t: now() });
send({ lords: 'recording' });
