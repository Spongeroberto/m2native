// One sandbox run for several docs/gaps.md rows (155, 169, 205, 166/167,
// 107): what the game does on a building's temporary action and a hero's
// class upgrade, on a production cancel, when a new building fells trees,
// which events add event-log rows, and how the jailer rehomes heroes.
// Drive it with exec.js (`recruit`, `cancelprod`, `invent`, `buytmp`,
// `unitup`, `buildat`, `bldhp`...). Load after unpause.js. Only reads
// memory.
//
// Lines of <tmp>/m2oracle-<pid>-bldrows.jsonl (t = quant counter):
//   {ev:"new", e, name, pos}            a unit seen first (0x4ebb90)
//   {ev:"tmp_add"|"tmp_start"|"tmp_remove"|"pets_cast"|"pets_remove", ...}
//       temporary action holder add 0x565e30 (ret), start 0x5657f0,
//       remove 0x5658b0, ActionManager cast 0x70d6f0, removePets 0x4a1d30
//   {ev:"upg_exec", ph, money}         UpgradeUnitActionUserAction 0x636c40
//   {ev:"upg_swap", e, name}           the swap 0x564720
//   {ev:"cancel", id, name, req, price, started, refund, count0, count1}
//       DeleteProductionRequestUserAction 0x636060: the request 0x5af970
//       found (+0x54 price, +0x58), the refund 0x656080, the per-building
//       count 0x5800a0 before and after
//   {ev:"spawnfx", ecx, args}          BuildingSpawnEffect_WoodCutter 0x42f8f0
//   {ev:"fell", e, name, pos}          a tree falls (0x65d850)
//   {ev:"evlog", id, data}             EventLogPanel handler 0x5ccca0
//   {ev:"row", fn, ecx, args}          a row added (0x5cf930 / 0x5cfb10)
//                                      while the handler runs
//   {ev:"row", fn:"5cf9e0", text, ent} the research row (0x6ad168): its
//       EventFocusEntity ctor 0x5cf9e0 takes the text as a std::string by
//       value at esp+8 and the focus entity at esp+0x24 [O REA 0x5cf9e0]
//   {ev:"logrow", text, image, advisor, id} every row's base ctor 0x5cbd00
//   {ev:"findhome", unit, found}      FindHome 0x7172c0 (unit = Owner(this+8))
//   {ev:"sethome", unit, home}         0x716fc0(unit, home)
'use strict';
const dir = Process.getTmpDir ? Process.getTmpDir() : '.';
// A second load in the same process appends to the same file.
const out = new File(dir + '/m2oracle-' + Process.id + '-bldrows.jsonl', 'a');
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
// eExtender::Owner (scene.dll export): the entity an extender belongs to.
const ownerExp = sc.enumerateExports().find((x) => x.name.indexOf('Owner@eExtender@xEntity') >= 0);
const ownerFn = ownerExp ? new NativeFunction(ownerExp.address, 'pointer', ['pointer'], 'thiscall', { exceptions: 'propagate' }) : null;
const owner = (x) => { try { return ownerFn ? ownerFn(x) : ptr(0); } catch (e) { return ptr(0); } };
const who = (x) => { const o = owner(x); return o.isNull() ? null : { e: hex(o), id: o.add(0xa8).readU16(), name: nameOf(o), pos: pos(o) }; };
const bits = (f) => { const b = Memory.alloc(4); b.writeFloat(f); return b.readU32(); };
const attach = (va, h) => { try { Interceptor.attach(ptr(va), h); } catch (e) { log({ ev: 'hookfail', va: hex(ptr(va)), err: String(e) }); } };

// units seen
const seen = new Set();
attach(0x4ebb90, { onEnter() { try { const o = this.context.ecx.add(0x14).readPointer(); const k = o.toString(); if (seen.has(k)) return; seen.add(k); log({ ev: 'new', t: now(), e: k, name: nameOf(o), pos: pos(o) }); } catch (e) {} } });

// row 155
for (const [va, ev] of [[0x5657f0, 'tmp_start'], [0x4a1d30, 'pets_remove']]) {
  attach(va, { onEnter() { log({ ev, t: now(), ecx: hex(this.context.ecx), args: words(this.context.esp, 3), ret: hex(this.returnAddress) }); } });
}
attach(0x565e30, { onEnter() { this.r = { ev: 'tmp_add', t: now(), ecx: hex(this.context.ecx), args: words(this.context.esp, 3) }; }, onLeave(rv) { this.r.ret = rv.toUInt32(); log(this.r); } });
const nf = (a, r, args, abi) => new NativeFunction(ptr(a), r, args, abi, { exceptions: 'propagate' });
const seGet = new NativeFunction(ptr(0x87d79c).readPointer(), 'pointer', ['pointer'], 'mscdecl', { exceptions: 'propagate' });
const money = () => { try { const ks = seGet(ptr(0xacfeec)); const k = ks.add(0x18).readPointer().add(4 * ks.add(0x24).readS32()).readPointer(); return k.add(4).readU32(); } catch (e) { return null; } };
attach(0x636c40, { onEnter() { log({ ev: 'upg_exec', ph: 'in', t: now(), money: money() }); }, onLeave() { log({ ev: 'upg_exec', ph: 'out', t: now(), money: money() }); } });
attach(0x564720, { onEnter() { const e = this.context.ecx; log({ ev: 'upg_swap', t: now(), e: hex(e), name: nameOf(e), args: words(this.context.esp, 3) }); } });

// row 169
let cancel = null;
attach(0x636060, {
  onEnter(a) { cancel = { ev: 'cancel', t: now(), id: null, name: null, money0: money() }; try { cancel.id = a[0].readU16(); cancel.name = stdString(a[1]); } catch (e) {} },
  onLeave() { const c = cancel; cancel = null; if (!c) return; try { if (c.countp) c.count1 = ptr(c.countp).readS32(); } catch (e) {} c.money1 = money(); log(c); },
});
attach(0x5af970, { onLeave(rv) { if (!cancel || cancel.req !== undefined) return; cancel.req = hex(rv); if (!rv.isNull()) { try { cancel.price = rv.add(0x54).readFloat(); cancel.started = rv.add(0x58).readU32(); } catch (e) {} } } });
attach(0x57ddb0, { onLeave(rv) { if (cancel) cancel.queueEntry = hex(rv); } });
attach(0x656080, { onEnter() { if (cancel) cancel.refund = { ecx: hex(this.context.ecx), args: words(this.context.esp, 2) }; } });
attach(0x5800a0, { onLeave(rv) { if (!cancel) return; cancel.countp = hex(rv); try { cancel.count0 = rv.readS32(); } catch (e) {} } });

// row 205
attach(0x42f8f0, { onEnter() { const sp = this.context.esp; const a = words(sp, 3); let b = null; try { const o = ptr(a[0]); b = { e: hex(o), id: o.add(0xa8).readU16(), name: nameOf(o), pos: pos(o) }; } catch (e) {} log({ ev: 'spawnfx', t: now(), ecx: hex(this.context.ecx), args: a, b }); } });
// The WoodCutter's query (0x42f8a0): the eObb2 it builds from the build
// area zone (four floats, then the two half extents already times 1.5).
attach(0x42f8a0, { onEnter() { try { const b = this.context.esp.add(4).readPointer(); log({ ev: 'fellbox', t: now(), box: [0, 1, 2, 3, 4, 5].map((i) => b.add(4 * i).readFloat()) }); } catch (e) { log({ ev: 'fellbox', t: now(), err: String(e) }); } } });
// ActionManager steps for the call-to-arms count: start 0x70d1f0, state 1->2
// 0x70c6c0, execute 0x70ca60, end 0x70bf90; ECX +0x38 action, +0x3c state.
for (const [va, ev] of [[0x70d1f0, 'am_start'], [0x70c6c0, 'am_s12'], [0x70ca60, 'am_exec'], [0x70bf90, 'am_end']]) {
  attach(va, {
    onEnter() { const c = this.context.ecx; this.r = { ev, t: now(), ecx: hex(c) }; try { this.r.act = c.add(0x38).readS32(); this.r.st = c.add(0x3c).readS32(); this.r.busy = c.add(0x4c).readU8(); this.r.tgt = hex(c.add(0x40).readPointer()); } catch (e) {} },
    onLeave(rv) { const c = ptr(this.r.ecx); try { this.r.st2 = c.add(0x3c).readS32(); } catch (e) {} this.r.ret = rv.toInt32(); log(this.r); },
  });
}
attach(0x4a1cc0, { onLeave(rv) { log({ ev: 'pet_canuse', t: now(), ret: rv.toInt32() & 0xff }); } });
// The summon handler (effect type 2), reached through a runtime table.
attach(0x4a94e0, { onEnter() { log({ ev: 'summon', t: now(), ecx: hex(this.context.ecx), args: words(this.context.esp, 4) }); } });
attach(0x65d850, { onEnter() { log({ ev: 'fell', t: now(), ext: hex(this.context.ecx), tree: who(this.context.ecx) }); } });

// rows 166/167
let inLog = 0;
attach(0x5ccca0, {
  onEnter(a) { inLog++; const ev = a[0]; let id = null, w = null; try { w = [ev.readU32(), ev.add(4).readU32(), ev.add(8).readU32()]; } catch (e) {} log({ ev: 'evlog', t: now(), p: hex(ev), w }); },
  onLeave() { inLog--; },
});
for (const [va, fn] of [[0x5cf930, '5cf930'], [0x5cfb10, '5cfb10']]) {
  attach(va, { onEnter() { if (!inLog) return; const sp = this.context.esp; const args = words(sp, 4); const strs = args.map((x) => { try { return stdString(ptr(x)); } catch (e) { return null; } }); log({ ev: 'row', t: now(), fn, ecx: hex(this.context.ecx), args, strs }); } });
}

attach(0x5cf9e0, { onEnter() { if (!inLog) return; const sp = this.context.esp; let e = null; try { e = sp.add(0x24).readPointer(); } catch (x) {} log({ ev: 'row', t: now(), fn: '5cf9e0', ecx: hex(this.context.ecx), text: stdString(sp.add(8)), a1: (() => { try { return stdString(sp.add(4).readPointer()); } catch (x) { return null; } })(), words: words(sp, 12), ent: e ? hex(e) : null, name: e ? nameOf(e) : null }); } });

// Every row's base: IEventLogAction ctor 0x5cbd00 (thiscall: text,
// image, advisor as std::string*, id; copies them to +4, +0x20, +0x3c and
// the id to +0x58) [O REA 0x5cbd00]. Quest rows (0x6ad19e / 0x6ad1a0)
// call it directly; the focus rows through 0x5cf930 / 0x5cf9e0 / 0x5cfb10.
attach(0x5cbd00, {
  onEnter() { this.o = inLog ? this.context.ecx : null; },
  onLeave() { const o = this.o; if (!o) return; const r = (k) => { try { return stdString(o.add(k)); } catch (e) { return null; } }; log({ ev: 'logrow', t: now(), ecx: hex(o), text: r(4), image: r(0x20), advisor: r(0x3c), id: o.add(0x58).readS32() }); },
});

// row 107
attach(0x7172c0, {
  onEnter() { this.r = { ev: 'findhome', t: now(), unit: who(this.context.ecx.add(8)) }; },
  onLeave(rv) { this.r.found = rv.toInt32() & 0xff; log(this.r); },
});
// 0x716fc0(unit entity, home entity): FindHome 0x7172c0 calls it with
// Owner(this+8) and the chosen building [O REA pseudocode 0x7172c0].
const ent = (o) => { try { return o.isNull() ? null : { e: hex(o), id: o.add(0xa8).readU16(), name: nameOf(o), pos: pos(o) }; } catch (e) { return null; } };
attach(0x716fc0, { onEnter(a) { log({ ev: 'sethome', t: now(), unit: ent(a[0]), home: ent(a[1]) }); } });
// row 92: RandomizerLootPickUpStrategy 0x414dc0(hero, chest): one rand
// % 100 against the shares picks 0x414b00 (armour), 0x414330 (weapon),
// 0x414050, 0x413d50 (potion) or 0x414880 (artefact); if that gives
// nothing, gold 1..N through GiveMoney 0x718280 [O REA pseudocode].
let inChest = null;
attach(0x414dc0, {
  onEnter(a) { inChest = { ev: 'chest', t: now(), hero: ent(a[0]), chest: ent(a[1]), seed: null, calls: [] }; try { const r = ptr(0xa0eef4); inChest.shares = [0xa0eef4, 0xa0efb4, 0xa0f074, 0xa0f0a4, 0xa0ee28].map((x) => ptr(x).readS32()); } catch (e) {} },
  onLeave() { if (inChest) log(inChest); inChest = null; },
});
for (const [va, fn] of [[0x414b00, 'armour'], [0x414330, 'weapon'], [0x414050, '414050'], [0x413d50, 'potion'], [0x414880, 'artefact']]) {
  attach(va, { onLeave(rv) { if (inChest) inChest.calls.push([fn, rv.toInt32() & 0xff]); } });
}
attach(0x718280, { onEnter() { if (inChest) inChest.calls.push(['gold', this.context.esp.add(4).readFloat()]); } });
log({ ev: 'loaded', t: now() });
send({ bldrows: 'recording' });
