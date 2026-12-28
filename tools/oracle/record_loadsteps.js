// Charge every step of the synced generator to the instruction that loaded
// the generator pointer just before it, in every module, so the level-load
// steps that record_rng.js put on 'other' (43,664 on single_03, round G)
// get a site (docs/missions.md §8.2, gaps row 105).
//
// The readers come from a static list built with REA (round 15): for each
// game module that imports gembase's ?randomizer@xRnd@@3PAVeRandomizer@1@A
// (inspect_pe_imports), every instruction that loads the import slot, from
// REA xrefs on the slot cross-checked with search_bytes for `A1 disp32`
// (mov eax, [slot]) and `8B /r disp32`, mod 00 rm 101 (mov r32, [slot]);
// all xrefs were such movs. gembase never addresses the variable by VA.
// No runtime scanning: two runs that scanned at run time (round 14, pids
// 26780 and 7140) made the game exit. Before each probe goes in, the bytes
// at the address are checked against the expected opcode and slot (rebased
// if the module moved); a mismatch is skipped and reported in 'bad'.
// The LCG is inlined after every load, so the steps between one probe and
// the next are charged to the earlier one; a step after NextQuant and
// before any probe goes to 'quant'. No hardware watchpoint (one crashed the
// game during a mission load, record_rng.js).
//
// Load right after attaching, before startmission.js. Only reads memory.
// Lines of <tmp>/m2oracle-<pid>-loadsteps.jsonl:
//   {ev:"sites", n, bad, by:{module:n}}   once, the probed readers
//   {ev:"q", t, c, d:{site:n}}            each quant whose counter moved
//                                         (site = module:address of the load)
//   {ev:"reset", t, from, c}              the counter was set back (seeding)
//   {ev:"b", at:"in"|"out", net, t, c, d:{site:n}, seq:[[site,n]...]}
//      at the entry and return of each path network Build (scene 0x100faee0,
//      thiscall, ecx the network [O, REA]): the steps since the last such
//      line, by site and in order (runs of one site; at most 50,000 runs,
//      then 'cut'). The 'q' lines still count every step.
//   {ev:"b", at:"quant", ...}  the same at the end of a quant whose steps
//      since the last Build or quant line are not empty and a Build ran in
//      it or the line before was a Build's (the load quant's tail).
//      Then one for each of the next QB - 1 quants with steps.
//   's' on every 'b' line: the synced state then.
//   'zq' on every 'b' line: the entities whose eZones::Quant timer starts.
//   'place' / 'protect' lines: see the hooks below.
//   'st' / 'su' / 'gone' (main storage), 'ps' (path storage), 'tk' (castle
//   units' and peasants' task starts and stops), 'rs' (Periodic random
//   starts), 'sub' (infrequent quant subscriptions), 'bn' (unit boundary
//   rebuilds), 'an' / 'aq' / 'anf' (named units' animations): see their
//   blocks below.
//   Longer runs: <tmp>/m2oracle-<pid>-loadsteps-cfg.json (written before
//   loading) may set the game-time limits in ms, {"mv", "st", "tk", "sub",
//   "bn", "an"}, and {"units": "REGEX"} for the def names the 'bn', 'an' and
//   'aq' lines follow (default the six map-13 kinds below). Without it the
//   limits are those of run anim13-13568.
//   {ev:"nq", t}   every quant's end up to game time MV_UNTIL ms, drawn or
//      not, so the port can replay the game's frames.
//   {ev:"mv", t, o, dt, before, after, fwd, moving, speed, mode}  each FootMover
//      tick (0x4ebb90, thiscall, ecx the mover; owner +0x14, its position
//      +0x54..+0x5c, its facing +0x30/+0x34 after the tick; speed +0x74,
//      mode +0x78, moving +0x90 after the tick)
//      up to game time MV_UNTIL ms (record_movement.js's hook).
//   {ev:"av", t, o, new, off0, off1, nb:[[mover, owner, moving]], qb, ar}  each
//      avoidance call (0x41f760, cdecl: entity, profile, old*, new*,
//      offset*): the path offset before and after, and every neighbour
//      whose mover it asked IsMoving (0x4ed620, vt+0x74) in the call.
//   {ev:"fp", t, o, seg, ct, rc, rr, sb}  each FollowPath (0x4baa50,
//      thiscall, ecx the PathHandle, first argument the entity) as it
//      returns: controller segment +0x44 and t +0x48, repathCount +0x88,
//      repathRequest +0x81, start blocked +0x1354.
//   'timers' on every 'b' line: the random-phase starts of scene.dll's
//      periodic timers since the last line, by the caller of the check
//      0x10013410 (thiscall: the timer, float period [O, REA decompile]; a
//      timer of 0 starts, 0x10013300 drawing its phase), keyed
//      'synced ' or 'std ' (whether the synced counter moved in the call)
//      plus 'module:address of the return' plus '/period'. (Run H hooked
//      0x10013300, whose only caller is 0x10013410, so it saw one key.)
'use strict';
const dir = Process.getTmpDir ? Process.getTmpDir() : '.';
const out = new File(dir + '/m2oracle-' + Process.id + '-loadsteps.jsonl', 'w');
const CFG = (() => { try { return JSON.parse(File.readAllText(dir + '/m2oracle-' + Process.id + '-loadsteps-cfg.json')); } catch (e) { return {}; } })();
const lim = (k, v) => (typeof CFG[k] === 'number' ? CFG[k] : v);
const UNITS_RE = CFG.units ? new RegExp(CFG.units) : /^(guard_veteran|peasant_male|peasant_female|taxer|boss_ogre|hero_elf)$/;
out.write(JSON.stringify({ ev: 'start', frida: Frida.version, cfg: CFG }) + '\n');
out.flush();
const nowPtr = ptr(0x87d090);
const now = () => { const q = nowPtr.readPointer(); return q.isNull() ? -1 : q.readU32(); };
const gem = Process.getModuleByName('gembase.dll');
// The variable itself (its export; the exe's IAT slot 0x87d0d0 holds the same
// address).
const RP = gem.findExportByName('?randomizer@xRnd@@3PAVeRandomizer@1@A') || ptr(0x87d0d0).readPointer();
// The synced object is the variable + 0x550 (+0 state, +4 counter); the
// variable points at xRnd::std (+0x548) while rendering (record_rng.js).
const synced = RP.add(0x550);
const count = () => synced.add(4).readU32();
out.write(JSON.stringify({ ev: 'var', at: RP.toString(), c: count() }) + '\n');
out.flush();

// [module, preferred base, slot VA, sites]: each site is the offset from
// the base in hex, with a trailing 'x' for `A1 disp32` (5 bytes), else
// `8B modrm disp32` (6 bytes). Majesty2.exe: 121 sites in procedures plus
// 0x4e26d0, 0x5b3d80 and 0x685750, which REA decodes as mov eax,[0x87d0d0]
// but puts in no procedure (data-referenced entries).
const LIST = [
  ['Majesty2.exe', 0x400000, 0x87d0d0, 'a949 11dd3x 11e03 13dabx 140d6x 14199x 14345x 148c7x 14b15x 14dd5x 14ef7x 1b47fx 1c978x 1ca13 21b93 21bb3x 39fbf 3a009 3a02a 3a045x 62a7ax 62a9dx 62b62x 62b85x 62d63x 62d86 7682bx 76a0d 76a90x 76b3c 8f1a2x 8f20b 8f6dax 8f960 9e3dbx 9fd52 9fddfx 9fe35 a91c5x b63fex b68c5 b6ab2x b6e6b bae60 bae90 c7bc5x c87b8x e26d0x e64c8x f7bd0 104afb 117726 1177e3x 117852 118193x 11dc95 127dfc 12c0b3 12de71x 12dfcbx 12e017x 135edcx 141356 14302ex 14305ax 14308bx 14502bx 145461 14546f 14547dx 1454d5x 145937 145945 145953x 145cbc 159d65x 159de0 159e6dx 15a0a3x 15a0e1 1623e9 16242bx 1687ce 1687fcx 168829 1688ac 16896dx 168a2e 16e2a4x 1740bax 19416bx 19428bx 1b3d80x 2588f3x 2589d5 258a49x 258a81 25d954 25d96f 25d98ax 25da74 26c841x 26c8a8 26c8fb 26c950x 285750x 287d81x 28a982 28c573x 28d314x 28d451 28e470x 28ffa4 2b6120x 2bbcefx 2bbe2c 2c2176 2ded1bx 305435 319480 31be88 31c086 345340x 34539dx'],
  ['scene.dll', 0x10000000, 0x10119534, '1330ax 2bd76x 2be04 31cb9x 31cd8 31d02x 326d9x 326f5x 3270d 3279cx 32bd7 32bf1 32cb8x 32d2bx 32ef2x 4ed81 5d898x 5d8b3 5d917x 6770a 6adec 742ebx 74305 74320x 74404 8d99cx b1e6ax bb112x bb1b1x bb334 bbe00x bbe41 bbf7a bc239x bc271 bc28c bc543x bc57f bc5cd bc664 bc6b2 bc740x bc85a bc86ex c9d9a c9db0x cac96x cace2 cb67f cb997 d855c e2dd3x e3072x ee4c3x ee4e2x ef90fx efb14 effa2x effbc f00f0 f010d ffa34 ffb64'],
  ['render.dll', 0x10000000, 0x100643b0, '11896x 1193c 12953 129a5 12c18 12e64x 1347dx 13502x 185d5 18616 18662 19732 4a301 4a61d'],
  ['features.dll', 0x10000000, 0x1003c354, '4773 47cfx 481a 48bcx 491c 4968 4987x 49a1x 4a0e 4ac0 4b72x 4bf2 4c3e 5e30x 60ce be07 bf23x 1454ax 1b614 202ad 21a0ax 24cf5 26037 26083x 317f5 35f26'],
  ['ps.dll', 0x10000000, 0x1000b188, '48c0x 6e39x 6e7e 70da 72e6 7475 7ce0 7ed5 815c 8395x 8454 85e1x 8789 9cb0 9e3d'],
  ['features.ed.dll', 0x10000000, 0x100102d4, '3e03 4100 4950 49c4 4a54x 4aaf 4fdfx 50b8 5649 56ff 57b9x 5851 614e 61ebx 628e 631e a287x'],
  ['app.dll', 0x10000000, 0x1001a45c, 'ead3x ecb2x ecd1x ecf4x ed0ex edbfx ee5e eea6'],
  ['editor.dll', 0x10000000, 0x100596ec, '25e28 25fab 25ff8x 4d8dcx 4d8f6 4d911x'],
  ['geometry.dll', 0x10000000, 0x10021178, '77d4 7892'],
  ['traceable.dll', 0x10000000, 0x1000d0fc, 'b52f b768'],
  ['Multiplayer.dll', 0x10000000, 0x1006e370, '1f3a0'],
];

const readers = [];
const by = {};
const bad = [];
for (const [name, pref, slotVa, list] of LIST) {
  const mod = Process.findModuleByName(name);
  if (!mod) continue;
  const slot = mod.base.add(slotVa - pref).toUInt32();
  for (const tok of list.split(' ')) {
    const a1 = tok.endsWith('x');
    const off = parseInt(a1 ? tok.slice(0, -1) : tok, 16);
    const at = mod.base.add(off);
    const site = name.split('.').slice(0, -1).join('.') + ':0x' + (pref + off).toString(16);
    let ok = false;
    try {
      ok = a1 ? at.readU8() === 0xa1 && at.add(1).readU32() === slot
        : at.readU8() === 0x8b && (at.add(1).readU8() & 0xc7) === 0x05 && at.add(2).readU32() === slot;
    } catch (e) { ok = false; }
    if (ok) { readers.push([at, site]); by[name] = (by[name] || 0) + 1; } else bad.push(site + ':bytes');
  }
}

let d = {}, last = 'start', lastC = count();
const QB = 100;
let qb = 0;
let sd = {}, seq = [], cut = 0, timers = {}, lastB = false, zq = [];
function settle() {
  const c = count();
  const dc = (c - lastC) >>> 0;
  if (dc > 0x1000000) { out.write(JSON.stringify({ ev: 'reset', t: now(), from: lastC, c }) + '\n'); lastC = c; return; }
  if (dc) {
    d[last] = (d[last] || 0) + dc;
    sd[last] = (sd[last] || 0) + dc;
    const r = seq.length ? seq[seq.length - 1] : null;
    if (r && r[0] === last) r[1] += dc; else if (seq.length < 50000) seq.push([last, dc]); else cut += dc;
    lastC = c;
  }
}
function mark(at, net) {
  settle();
  out.write(JSON.stringify({ ev: 'b', at, net: net.toString(), t: now(), c: lastC, s: synced.readU32(), d: sd, seq, cut, timers, zq }) + '\n');
  out.flush();
  sd = {}; seq = []; cut = 0; timers = {}; zq = [];
  lastB = at !== 'quant';
}
// The candidates go to the file before any probe goes in, then each probe
// is logged as it goes in, so a crash shows where.
out.write(JSON.stringify({ ev: 'candidates', n: readers.length, by, bad }) + '\n');
out.flush();
// Set <tmp>/m2oracle-<pid>-loadsteps-scan.txt to "1" to check the list
// without probing.
let scanOnly = false;
try { scanOnly = File.readAllText(dir + '/m2oracle-' + Process.id + '-loadsteps-scan.txt').trim() === '1'; } catch (e) { /* probe */ }
for (const [at, site] of scanOnly ? [] : readers) {
  out.write(JSON.stringify({ ev: 'attach', site }) + '\n');
  out.flush();
  // The Periodic random start's draw (0x48f6da in 0x48f6d0) also writes
  // 'rs' to 15 s: the time, the counter before it, the timer (ecx) and a
  // fuzzy backtrace (4 frames), to tell whose timer starts.
  const rs = site === 'Majesty2:0x48f6da';
  try {
    Interceptor.attach(at, function () {
      settle();
      last = site;
      if (rs) {
        const tn = now();
        if (tn >= 0 && tn <= 15000) {
          let bt = [];
          try { bt = Thread.backtrace(this.context, Backtracer.FUZZY).slice(0, 4).map((a) => a.toString()); } catch (x) { /* none */ }
          out.write(JSON.stringify({ ev: 'rs', t: tn, c: count(), ecx: this.context.ecx.toString(), bt }) + '\n');
        }
      }
    });
  } catch (e) { bad.push(site + ':' + e); }
}
if (!scanOnly) {
  const sc = Process.getModuleByName('scene.dll');
  const check = sc.base.add(0x13410);
  if (check.readU8() === 0x51 || check.readU8() === 0x83 || check.readU8() === 0x8b || check.readU8() === 0x55) {
    Interceptor.attach(check, {
      onEnter() {
        if (this.context.ecx.readU32() !== 0) return;
        const ra = this.returnAddress;
        const m = Process.findModuleByAddress(ra);
        const per = this.context.esp.add(4).readFloat();
        this.k = (m ? m.name.split('.')[0] + ':0x' + ra.sub(m.base).add(0x10000000).toString(16) : ra.toString()) + '/' + per.toFixed(4);
        this.c = count();
      },
      onLeave() {
        if (this.k === undefined) return;
        // Synced when the synced counter moved in the call; else the
        // variable pointed at xRnd::std (rendering).
        const k = (count() !== this.c ? 'synced ' : 'std ') + this.k;
        timers[k] = (timers[k] || 0) + 1;
      },
    });
  } else {
    out.write(JSON.stringify({ ev: 'timers-skip', b: check.readU8() }) + '\n');
  }
  // 'place' (0x421ac0(entity, pos, origin), cdecl [O]) and 'protect'
  // (0x4c7f20(entity, target), ecx the params [O]) lines: the positions
  // (+0x54) of the entities and points, read only, for the order of the
  // spawns and the protector-target pairs of a script's Protect entity.
  const xy = (p) => { try { return [p.readFloat(), p.add(4).readFloat()]; } catch (e) { return null; } };
  // The entity's name (std::string at +0x84, as record_lateset.js reads it).
  const entName = (e) => { try { const p = e.add(0x84); return (p.add(0x18).readU32() >= 16 ? p.add(4).readPointer() : p.add(4)).readCString(); } catch (x) { return null; } };
  const arg = (ctx, i) => ctx.esp.add(4 + 4 * i).readPointer();
  const exe = Process.getModuleByName('Majesty2.exe').base;
  if (exe.add(0x21ac0).readU8() !== 0xcc) {
    Interceptor.attach(exe.add(0x21ac0), {
      onEnter() {
        settle();
        out.write(JSON.stringify({ ev: 'place', t: now(), c: lastC, s: synced.readU32(), e: xy(arg(this.context, 0).add(0x54)), p: xy(arg(this.context, 1)), o: xy(arg(this.context, 2)) }) + '\n');
      },
    });
  }
  if (exe.add(0xc7f20).readU8() !== 0xcc) {
    Interceptor.attach(exe.add(0xc7f20), {
      onEnter() {
        settle();
        const a0 = arg(this.context, 0), a1 = arg(this.context, 1);
        out.write(JSON.stringify({ ev: 'protect', t: now(), c: lastC, s: synced.readU32(), a0: a0.isNull() ? null : xy(a0.add(0x54)), a1: a1.isNull() ? null : xy(a1.add(0x54)), a1raw: a1.toString() }) + '\n');
      },
    });
  }
  // 'curve' lines: FootMover's curve build 0x4bc330(points, params, handle,
  // dir, useDir), cdecl, called from 0x4bc460 [O]: the path points (an
  // std::vector<Vec2>, begin +4, end +8), the facing, useDir and the
  // params' radii (+0x10, +0x14); 'traj' lines: each xPather::PassageCost
  // over a trajectory (scene 0x100ef890(handle, traj, t0, t1, ...)) with
  // the trajectory's vtable offset and first 10 words, t0 and t1 (raw
  // bits). The first 80 and 400, read only.
  let ncurve = 0, ntraj = 0;
  const us = (p, n) => { const a = []; for (let i = 0; i < n; i++) a.push(p.add(4 * i).readU32()); return a; };
  if (exe.add(0xbc330).readU8() !== 0xcc) {
    Interceptor.attach(exe.add(0xbc330), {
      onEnter() {
        if (ncurve >= 80) return;
        ncurve++;
        settle();
        const v = arg(this.context, 0), prm = arg(this.context, 1);
        const b = v.add(4).readPointer(), e = v.add(8).readPointer();
        const pts = [];
        for (let q = b; q.compare(e) < 0 && pts.length < 64; q = q.add(8)) pts.push(xy(q));
        out.write(JSON.stringify({ ev: 'curve', t: now(), c: lastC, s: synced.readU32(), pts, dir: xy(arg(this.context, 3)), use: this.context.esp.add(20).readU8(), r: [prm.add(0x10).readFloat(), prm.add(0x14).readFloat()] }) + '\n');
      },
    });
  }
  Interceptor.attach(sc.base.add(0xef890), {
    onEnter() {
      if (ntraj >= 400) return;
      ntraj++;
      settle();
      const sp = this.context.esp, tr = sp.add(8).readPointer();
      out.write(JSON.stringify({ ev: 'traj', c: lastC, s: synced.readU32(), vt: tr.readPointer().sub(sc.base).toString(), raw: us(tr, 10), t0: sp.add(0xc).readU32(), t1: sp.add(0x10).readU32() }) + '\n');
    },
  });
  // 'zq' on every 'b' line: the entities whose `eZones::Quant` (scene
  // 0x10097d70, thiscall [O]) starts its timer (+0xb8 still 0), in order,
  // as the synced counter then and the owner's (+0x14) position (+0x54)
  // and name.
  const zquant = sc.base.add(0x97d70);
  if (zquant.readU8() !== 0xcc) {
    Interceptor.attach(zquant, {
      onEnter() {
        const z = this.context.ecx;
        if (z.add(0xb8).readU32() !== 0) return;
        settle();
        const e = z.add(0x14).readPointer();
        if (zq.length < 5000) zq.push([lastC, e.isNull() ? null : xy(e.add(0x54)), e.isNull() ? null : entName(e)]);
      },
    });
  }
  const build = Process.getModuleByName('scene.dll').base.add(0xfaee0);
  Interceptor.attach(build, {
    onEnter() { this.net = this.context.ecx; mark('in', this.net); },
    onLeave() { mark('out', this.net); },
  });
}
const nq = Process.getModuleByName('scene.dll').getExportByName('?NextQuant@eQuantControl@xScene@@QAEXXZ');
Interceptor.attach(nq, {
  onLeave() {
    settle();
    // The first quant after the load and the QB - 1 after it each get a
    // 'b' line (sites in order, zone starts), to place later quants.
    if ((lastB || (qb > 0 && qb < QB)) && seq.length) {
      mark('quant', ptr(0));
      qb++;
    }
    lastB = false;
    last = 'quant';
    const tn = now();
    if (tn >= 0 && tn <= MV_UNTIL) out.write(JSON.stringify({ ev: 'nq', t: tn, c: lastC }) + '\n');
    if (Object.keys(d).length) {
      out.write(JSON.stringify({ ev: 'q', t: now(), c: lastC, d }) + '\n');
      out.flush();
      d = {};
    }
  },
});
const MV_UNTIL = lim('mv', 15000);
const v3 = (p) => [p.readFloat(), p.add(4).readFloat(), p.add(8).readFloat()];
const qdelta = gem.getExportByName('?delta@eQuantImpl@@1MA');
Interceptor.attach(ptr(0x4ebb90), {
  onEnter() {
    this.rec = null;
    const tn = now();
    if (tn < 0 || tn > MV_UNTIL) return;
    try {
      const m = this.context.ecx;
      const o = m.add(0x14).readPointer();
      this.m = m; this.o = o;
      this.rec = { ev: 'mv', t: tn, c: count(), o: o.toString(), dt: qdelta.readFloat(), before: v3(o.add(0x54)), speed: m.add(0x74).readFloat(), mode: m.add(0x78).readU32() };
    } catch (e) { this.rec = null; }
  },
  onLeave() {
    if (!this.rec) return;
    try { this.rec.after = v3(this.o.add(0x54)); this.rec.moving = this.m.add(0x90).readU8(); this.rec.fwd = [this.o.add(0x30).readFloat(), this.o.add(0x34).readFloat()]; } catch (e) {}
    out.write(JSON.stringify(this.rec) + '\n');
  },
});
let inAvoid = null;
Interceptor.attach(ptr(0x41f760), {
  onEnter(args) {
    this.rec = null;
    const tn = now();
    if (tn < 0 || tn > MV_UNTIL) return;
    try {
      this.off = args[4];
      this.rec = { ev: 'av', t: tn, o: args[0].toString(), new: [args[3].readFloat(), args[3].add(4).readFloat()], off0: [this.off.readFloat(), this.off.add(4).readFloat()], nb: [] };
      inAvoid = this.rec;
    } catch (e) { this.rec = null; }
  },
  onLeave() {
    inAvoid = null;
    if (!this.rec) return;
    try { this.rec.off1 = [this.off.readFloat(), this.off.add(4).readFloat()]; } catch (e) {}
    out.write(JSON.stringify(this.rec) + '\n');
  },
});
Interceptor.attach(ptr(0x4ed620), {
  onEnter() { this.m = inAvoid ? this.context.ecx : null; },
  onLeave(ret) {
    if (!this.m || !inAvoid) return;
    try { inAvoid.nb.push([this.m.toString(), this.m.add(0x14).readPointer().toString(), ret.toInt32() & 0xff]); } catch (e) {}
  },
});
// The areas the avoidance query returns (scene.dll eArea::Intersect, this
// = the query area, arg 0 = std::vector<eArea const*>): for each, the
// area's entity (+8), category (+0xc), mask (+0x10), flags (+0x14) and its
// bounding object (+4): vtable and the first 12 dwords as floats.
// Written into the 'av' line as `ar`, with the query's bound as `qb`.
try {
  const isect = Process.getModuleByName('scene.dll').getExportByName('?Intersect@eArea@xSpatial@@QAEXAAV?$vector@PBUeArea@xSpatial@@V?$allocator@PBUeArea@xSpatial@@@std@@@std@@H@Z');
  const bound = (b) => {
    const f = [];
    for (let k = 1; k <= 12; k++) f.push(b.add(4 * k).readFloat());
    return [b.readPointer().toString(), f];
  };
  Interceptor.attach(isect, {
    onEnter(args) { this.v = inAvoid ? args[0] : null; this.q = this.context.ecx; },
    onLeave() {
      if (!this.v || !inAvoid) return;
      try {
        inAvoid.qb = bound(this.q.add(4).readPointer());
        const b = this.v.add(4).readPointer(), e = this.v.add(8).readPointer();
        const ar = [];
        for (let p = b; p.compare(e) < 0; p = p.add(4)) {
          const a = p.readPointer();
          ar.push([a.toString(), a.add(8).readPointer().toString(), a.add(0xc).readU32(), a.add(0x10).readU32(), a.add(0x14).readU32(), bound(a.add(4).readPointer())]);
        }
        inAvoid.ar = ar;
      } catch (e) { inAvoid.arerr = String(e); }
    },
  });
} catch (e) { out.write(JSON.stringify({ ev: 'err', at: 'eArea::Intersect', e: String(e) }) + '\n'); }
Interceptor.attach(ptr(0x4baa50), {
  onEnter(args) {
    this.h = null;
    const tn = now();
    if (tn < 0 || tn > MV_UNTIL) return;
    this.h = this.context.ecx; this.tn = tn; this.e = args[0];
  },
  onLeave() {
    if (!this.h) return;
    try {
      const h = this.h;
      out.write(JSON.stringify({ ev: 'fp', t: this.tn, o: this.e.toString(), seg: h.add(0x44).readU32(), ct: h.add(0x48).readFloat(), rc: h.add(0x88).readU32(), rr: h.add(0x81).readU8(), sb: h.add(0x1354).readU8() }) + '\n');
    } catch (e) {}
  },
});
// The main spatial storage (scene.dll xSpatial::MainStorage, the eStorage
// at extender +0x10; its point quadtree at +4: root min +4/+8, size
// +0xc/+0x10, leaf level +0x14, leaves at +0x20, 0x10 bytes each, a vector
// (+4 begin, +8 end) of (mask, eArea*) pairs [O, REA decompiles of
// 0x1010b060 / 0x1010ac80]). After the first quant every stored area is
// written once ('st': leaf, area, entity, entity name, category, mask,
// bound, the entity's matrix +0x30..+0x5c); after each quant to ST_UNTIL
// the areas of category bit 2 (units) whose box or leaf changed since the
// last dump, with their entity's name ('su'), and the areas that left
// ('gone').
try {
  const ms = new NativeFunction(Process.getModuleByName('scene.dll').getExportByName('?MainStorage@xSpatial@@YAAAVeStorage@1@XZ'), 'pointer', []);
  const bnd = (b) => { const f = []; for (let k = 1; k <= 6; k++) f.push(b.add(4 * k).readFloat()); return [b.readPointer().toString(), f]; };
  const ename = (e) => { try { const p = e.add(0x84); return (p.add(0x18).readU32() >= 16 ? p.add(4).readPointer() : p.add(4)).readCString(); } catch (x) { return null; } };
  const mat = (e) => { const f = []; for (let k = 0; k < 12; k++) f.push(e.add(0x30 + 4 * k).readFloat()); return f; };
  let dumped = false;
  const ST_UNTIL = lim('st', 40000);
  const seen = new Map();
  let now_ = new Set();
  const walk = (units) => {
    now_ = new Set();
    const t = ms().add(4);
    const lvl = t.add(0x14).readS32(), n = 1 << lvl, leaves = t.add(0x20).readPointer();
    const rows = [];
    for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) {
      const l = leaves.add((n * y + x) * 0x10);
      for (let p = l.add(4).readPointer(), e = l.add(8).readPointer(); !p.isNull() && p.compare(e) < 0; p = p.add(8)) {
        const a = p.add(4).readPointer(), cat = a.add(0xc).readU32();
        if (units && !(cat & 2)) continue;
        const ent = a.add(8).readPointer();
        const row = [x, y, a.toString(), ent.toString(), null, cat, a.add(0x10).readU32(), bnd(a.add(4).readPointer()), ent.isNull() ? null : mat(ent)];
        if (units) {
          const key = JSON.stringify([x, y, row[7][1]]);
          now_.add(row[2]);
          if (seen.get(row[2]) === key) continue;
          seen.set(row[2], key);
        }
        row[4] = ename(ent);
        rows.push(row);
      }
    }
    return { root: [t.add(4).readFloat(), t.add(8).readFloat(), t.add(0xc).readFloat(), t.add(0x10).readFloat()], lvl, rows };
  };
  Interceptor.attach(nq, {
    onLeave() {
      const tn = now();
      if (tn < 0 || tn > ST_UNTIL) return;
      try {
        // The first quant with a filled storage (the menu's quants come first).
        if (!dumped) { const w = walk(false); if (w.rows.length) { dumped = true; out.write(JSON.stringify(Object.assign({ ev: 'st', t: tn }, w)) + '\n'); } }
        else {
          const w = walk(true);
          const gone = [...seen.keys()].filter((k) => !now_.has(k));
          for (const k of gone) seen.delete(k);
          if (gone.length) w.gone = gone;
          out.write(JSON.stringify(Object.assign({ ev: 'su', t: tn }, w)) + '\n');
        }
      } catch (e) { out.write(JSON.stringify({ ev: 'err', at: 'storage', e: String(e) }) + '\n'); }
    },
  });
} catch (e) { out.write(JSON.stringify({ ev: 'err', at: 'MainStorage', e: String(e) }) + '\n'); }
// The path storage (xSpatial::PathStorage, scene 0x10109580; what
// IsPositionBlocked's area cost queries, eAreaCostIntegrator 0x100ef220)
// in full, at its first filled quant and at the first quants from 5.0 and
// 5.2 s (before and after the houses let their peasants out) ('ps': leaf,
// area, entity, entity name, category (+0xc), mask (+0x10), the area's
// words +0x14..+0x20, the bound's vtable and its first 10 floats).
try {
  const ps = new NativeFunction(Process.getModuleByName('scene.dll').getExportByName('?PathStorage@xSpatial@@YAAAVeStorage@1@XZ'), 'pointer', []);
  const pname = (e) => { try { const p = e.add(0x84); return (p.add(0x18).readU32() >= 16 ? p.add(4).readPointer() : p.add(4)).readCString(); } catch (x) { return null; } };
  const marks = [0, 5000, 5200];
  Interceptor.attach(nq, {
    onLeave() {
      const tn = now();
      if (tn < 0 || !marks.length || tn < marks[0]) return;
      try {
        const t = ps().add(4);
        const lvl = t.add(0x14).readS32(), n = 1 << lvl, leaves = t.add(0x20).readPointer();
        const rows = [];
        for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) {
          const l = leaves.add((n * y + x) * 0x10);
          for (let p = l.add(4).readPointer(), e = l.add(8).readPointer(); !p.isNull() && p.compare(e) < 0; p = p.add(8)) {
            const a = p.add(4).readPointer(), ent = a.add(8).readPointer(), b = a.add(4).readPointer();
            const w = []; for (let k = 0x14; k <= 0x20; k += 4) w.push(a.add(k).readU32());
            const f = []; for (let k = 1; k <= 10; k++) f.push(b.add(4 * k).readFloat());
            rows.push([x, y, a.toString(), ent.toString(), ent.isNull() ? null : pname(ent), a.add(0xc).readU32(), a.add(0x10).readU32(), w, b.readPointer().toString(), f]);
          }
        }
        if (!rows.length) return;
        while (marks.length && tn >= marks[0]) marks.shift();
        out.write(JSON.stringify({ ev: 'ps', t: tn, root: [t.add(4).readFloat(), t.add(8).readFloat(), t.add(0xc).readFloat(), t.add(0x10).readFloat()], lvl, rows }) + '\n');
      } catch (e) { marks.length = 0; out.write(JSON.stringify({ ev: 'err', at: 'pathstorage', e: String(e) }) + '\n'); }
    },
  });
} catch (e) { out.write(JSON.stringify({ ev: 'err', at: 'PathStorage', e: String(e) }) + '\n'); }
// The castle units' and peasants' task starts and stops to 15 s ('tk':
// TaskManager::SetCurrentTask 0x427d00 / Task::Stop 0x426a60 of an active
// task, as record_taskstart.js reads them, for owners named taxer,
// guard_veteran or peasant_*): the time, the entity, its name, position,
// the task's name literal (vt+0x10) and, for a stop, its status (+0x38).
try {
  const TK_UNTIL = lim('tk', 15000);
  const tkName = (e) => { try { const p = e.add(0x84); return (p.add(0x18).readU32() >= 16 ? p.add(4).readPointer() : p.add(4)).readCString(); } catch (x) { return null; } };
  const tkIds = {};
  const tkId = (task) => {
    try {
      const f = task.readPointer().add(0x10).readPointer(), k = f.toString();
      if (!(k in tkIds)) tkIds[k] = (f.readU8() === 0xb8 && f.add(5).readU8() === 0xc3) ? ptr(f.add(1).readU32()).readCString() : null;
      return tkIds[k];
    } catch (e) { return null; }
  };
  const tkWho = /^(taxer|guard_veteran|peasant_)/;
  const tkPos = (e) => { try { return [e.add(0x54).readFloat(), e.add(0x58).readFloat()]; } catch (x) { return null; } };
  const tkOwner = (task) => { try { return task.add(0x28).readPointer(); } catch (e) { return ptr(0); } };
  Interceptor.attach(ptr(0x427d00), function () {
    const tn = now();
    if (tn < 0 || tn > TK_UNTIL) return;
    const task = this.context.esp.add(4).readPointer(), e = tkOwner(task), nm = tkName(e);
    if (!nm || !tkWho.test(nm)) return;
    out.write(JSON.stringify({ ev: 'tk', at: 'set', t: tn, c: count(), e: e.toString(), n: nm, p: tkPos(e), task: task.toString(), id: tkId(task) }) + '\n');
  });
  Interceptor.attach(ptr(0x426a60), function () {
    const tn = now();
    if (tn < 0 || tn > TK_UNTIL) return;
    const task = this.context.ecx;
    try { if (task.add(0x34).readU8() === 0) return; } catch (x) { return; }
    const e = tkOwner(task), nm = tkName(e);
    if (!nm || !tkWho.test(nm)) return;
    out.write(JSON.stringify({ ev: 'tk', at: 'stop', t: tn, c: count(), e: e.toString(), n: nm, p: tkPos(e), task: task.toString(), id: tkId(task), status: task.add(0x38).readU32() }) + '\n');
  });
} catch (e) { out.write(JSON.stringify({ ev: 'err', at: 'tasks', e: String(e) }) + '\n'); }
// InfrequentQuantManager subscriptions (Subscribe 0x48f450, thiscall: the
// manager, then the subscriber, its interval (f32) and the real-time flag
// [O, REA decompile]) to 15 s ('sub'): the time, the subscriber, its
// vtable, the interval, the flag and the section count of its kind before
// and after (a new section's Periodic draws its random start, 0x48f6da,
// at its first tick).
try {
  const SUB_UNTIL = lim('sub', 15000);
  const nsec = (m, rt) => { try { const v = m.add(rt ? 0x18 : 8); const b = v.add(4).readPointer(), e = v.add(8).readPointer(); return b.isNull() ? 0 : e.sub(b).toInt32() >> 2; } catch (x) { return -1; } };
  Interceptor.attach(ptr(0x48f450), {
    onEnter() {
      const tn = now();
      this.on = tn <= SUB_UNTIL;
      if (!this.on) return;
      const sp = this.context.esp, sub = sp.add(4).readPointer();
      this.m = this.context.ecx;
      this.rt = sp.add(12).readU8() !== 0;
      let vt = null;
      try { vt = sub.readPointer().toString(); } catch (x) { /* none */ }
      this.rec = { ev: 'sub', t: tn, c: count(), sub: sub.toString(), vt, iv: sp.add(8).readFloat(), rt: this.rt, before: nsec(this.m, this.rt) };
    },
    onLeave() {
      if (!this.on) return;
      this.rec.after = nsec(this.m, this.rt);
      out.write(JSON.stringify(this.rec) + '\n');
    },
  });
  // Unsubscribe 0x48f100 (thiscall: the manager, then the subscriber).
  Interceptor.attach(ptr(0x48f100), {
    onEnter() {
      const tn = now();
      if (tn > SUB_UNTIL) return;
      const sub = this.context.esp.add(4).readPointer();
      let vt = null;
      try { vt = sub.readPointer().toString(); } catch (x) { /* none */ }
      out.write(JSON.stringify({ ev: 'unsub', t: tn, c: count(), sub: sub.toString(), vt }) + '\n');
    },
  });
} catch (e) { out.write(JSON.stringify({ ev: 'err', at: 'subscribe', e: String(e) }) + '\n'); }
const ST_UNTIL2 = lim('bn', 40000);
// Each boundary rebuild of a named unit to 40 s ('bn', scene.dll
// eZones::ConstructBoundary(box) 0x100978f0): the time, the entity, its name
// and matrix, the box it leaves in its argument, and per volume (eVolumes
// +0x24..+0x28, GetBoundaryPoints 0x10091ce0) the volume's local matrix
// (*(+0xc) + 0x50), its bone's matrix (*(+0x18) + 0x3c), the bone's version
// (+0x9c) and the frame it made (+0x20).
try {
  const scm = Process.getModuleByName('scene.dll');
  const vols = new NativeFunction(scm.getExportByName('?Volumes@xEntity@@YAPAVeVolumes@1@PBVeEntity@1@@Z'), 'pointer', ['pointer']);
  const cbx = scm.getExportByName('?ConstructBoundary@eZones@xEntity@@IAEXAAV?$eBoxGeneric@UVec3@@@xGeometry@@@Z');
  const fl = (p, n) => { const f = []; for (let k = 0; k < n; k++) f.push(p.add(4 * k).readFloat()); return f; };
  const nm = (e) => { try { const p = e.add(0x84); return (p.add(0x18).readU32() >= 16 ? p.add(4).readPointer() : p.add(4)).readCString(); } catch (x) { return null; } };
  const UNITS = UNITS_RE;
  Interceptor.attach(cbx, {
    onEnter(args) { this.z = this.context.ecx; this.box = args[0]; },
    onLeave() {
      const tn = now();
      if (tn < 0 || tn > ST_UNTIL2) return;
      try {
        const e = this.z.add(0x14).readPointer();
        const n = nm(e);
        if (!n || !UNITS.test(n)) return;
        const vv = vols(e);
        const vs = [];
        for (let p = vv.add(0x24).readPointer(), q = vv.add(0x28).readPointer(); !p.equals(q); p = p.add(4)) {
          const v = p.readPointer();
          const bone = v.add(0x18).readPointer();
          vs.push([fl(v.add(0xc).readPointer().add(0x50), 12), fl(bone.add(0x3c), 12), bone.add(0x9c).readU16(), fl(v.add(0x20), 12)]);
        }
        out.write(JSON.stringify({ ev: 'bn', t: tn, e: e.toString(), n, m: fl(e.add(0x30), 12), box: this.box.isNull() ? null : fl(this.box, 6), vs }) + '\n');
      } catch (x) { out.write(JSON.stringify({ ev: 'err', at: 'bn', e: String(x) }) + '\n'); }
    },
  });
} catch (e) { out.write(JSON.stringify({ ev: 'err', at: 'ConstructBoundary', e: String(e) }) + '\n'); }
// The named units' animations to AN_UNTIL ms (scene.dll, REA decompile
// scene-anim/scene-anim2/scene-state): 'an' each eAnimationSystem::Operation
// (0x10023d60, thiscall: tag, flags*, float, id*) with its entity (Owner of
// the system's skeleton +0x20), the tag's name, the flag bits and the float;
// 'aq' after each eAnimationSystem::Quant (0x10023a90) the system's animators
// (+0x10..+0x14): vtable (scene-relative), tag, and for a state animator
// (vt 0x1011bde8) frame +0x14 / speed +0x18, for a blend (vt 0x1011bc44)
// time +0x40 / duration +0x44. 'anf' once: the ANM_* flag values.
const AN_UNTIL = lim('an', 12000);
try {
  const scm = Process.getModuleByName('scene.dll');
  const owner = new NativeFunction(scm.getExportByName('?Owner@xBone@@YAPAVeEntity@xEntity@@PAVeBone@1@@Z'), 'pointer', ['pointer']);
  const nm = (e) => { try { const p = e.add(0x84); return (p.add(0x18).readU32() >= 16 ? p.add(4).readPointer() : p.add(4)).readCString(); } catch (x) { return null; } };
  const UNITS = UNITS_RE;
  const tagStr = (rec) => {
    for (const off of [0x0, 0x4, 0x8, 0xc, 0x10, 0x14]) {
      try {
        const o = rec.add(off);
        const size = o.add(0x14).readU32(), cap = o.add(0x18).readU32();
        if (size === 0 || size > 64 || cap < size || cap > 4096) continue;
        const str = (cap >= 16 ? o.add(4).readPointer() : o.add(4)).readCString();
        if (str && str.length === size && /^[\w\-. ]+$/.test(str)) return str;
      } catch (x) { /* next */ }
    }
    return null;
  };
  const flags = {};
  for (const x of scm.enumerateExports()) {
    if (x.type === 'variable' && /ANM_/.test(x.name)) { try { flags[x.name] = x.address.readU32(); } catch (y) { /* none */ } }
  }
  out.write(JSON.stringify({ ev: 'anf', flags }) + '\n');
  const ent = (sys) => { try { const sk = sys.add(0x20).readPointer(); if (sk.isNull()) return null; const e = owner(sk); if (e.isNull()) return null; const n = nm(e); return n && UNITS.test(n) ? [e, n] : null; } catch (x) { return null; } };
  const VT_STATE = scm.base.add(0x11bde8), VT_BLEND = scm.base.add(0x11bc44);
  const animators = (sys) => {
    const a = [];
    const b = sys.add(0x10).readPointer();
    if (b.isNull()) return a;
    for (let p = b, q = sys.add(0x14).readPointer(); !p.equals(q); p = p.add(4)) {
      const an = p.readPointer();
      const vt = an.readPointer();
      let tag = null;
      try { tag = tagStr(an.add(8).readPointer().add(4).readPointer()); } catch (x) { /* none */ }
      if (vt.equals(VT_STATE)) a.push(['s', tag, an.add(0x14).readFloat(), an.add(0x18).readFloat()]);
      else if (vt.equals(VT_BLEND)) a.push(['b', tag, an.add(0x40).readFloat(), an.add(0x44).readFloat()]);
      else a.push([vt.sub(scm.base).toString(), tag]);
    }
    return a;
  };
  Interceptor.attach(scm.getExportByName('?Operation@eAnimationSystem@xBone@@QAEPAVeAnimator@2@ABVeTag@@ABUeAnimationFlags@2@MABV?$eNamedId@UeAnimationFlags@xBone@@K$0PPPPPPPP@@@@Z'), {
    onEnter(args) {
      this.r = null;
      const tn = now();
      if (tn < 0 || tn > AN_UNTIL) return;
      const sys = this.context.ecx;
      const en = ent(sys);
      if (!en) return;
      let tag = null;
      try { tag = tagStr(args[0].readPointer()); } catch (x) { /* none */ }
      this.r = { sys, tn, e: en[0].toString(), n: en[1], tag, f: args[1].readU32(), x: this.context.esp.add(12).readFloat() };
    },
    onLeave() {
      if (!this.r) return;
      const r = this.r;
      try { out.write(JSON.stringify({ ev: 'an', t: r.tn, e: r.e, n: r.n, tag: r.tag, f: r.f, x: r.x, after: animators(r.sys) }) + '\n'); } catch (x) { out.write(JSON.stringify({ ev: 'err', at: 'an', e: String(x) }) + '\n'); }
    },
  });
  Interceptor.attach(scm.getExportByName('?Quant@eAnimationSystem@xBone@@MAEXXZ'), {
    onEnter() { this.sys = this.context.ecx; },
    onLeave() {
      const tn = now();
      if (tn < 0 || tn > AN_UNTIL) return;
      const en = ent(this.sys);
      if (!en) return;
      try { out.write(JSON.stringify({ ev: 'aq', t: tn, e: en[0].toString(), n: en[1], a: animators(this.sys) }) + '\n'); } catch (x) { out.write(JSON.stringify({ ev: 'err', at: 'aq', e: String(x) }) + '\n'); }
    },
  });
} catch (e) { out.write(JSON.stringify({ ev: 'err', at: 'anim', e: String(e) }) + '\n'); }
out.write(JSON.stringify({ ev: 'sites', n: readers.length, bad, by }) + '\n');
out.flush();
send({ loadsteps: readers.length, bad: bad.length, by, counter: lastC, t: now() });
