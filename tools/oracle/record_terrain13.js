// Map-13 run av2f, entry/exit hooks only, reads memory only (no
// NativeFunction calls).
// Item 1, the landscape queue of each path network (scene.dll, REA
// decompile scene-path/0x100fa1c0.c [O]): 0x100fa1c0 (fastcall, ECX the
// network) reads the queued boxes at +0xf8..+0xfc (16 bytes each: min x,
// min y, max x, max y, floats), takes out owned regions with 0x100f7c80
// and inserts new ones through 0x100f9ad0 -> 0x100f96f0.
//   {ev:"tq", net, boxes:[[4 bits]], obs:[[index, flags, bbox(4 bits),
//    costs(slots bits)]], free, rng}       on entry (all obstacles with
//                                           flag 8, the owned regions)
//   {ev:"trm", net, index, bbox}           0x100f7c80 inside it
//   {ev:"tins", net, raw, costs, index, bbox, flags}   0x100f96f0 inside it
//   {ev:"tdone", net, n, free, rng}        on exit (n = obstacle count)
// Item 2, the city's building put down (0x546e00, thiscall on the
// extender [O, rest-a/0x546e00.c]):
//   {ev:"city", ext, ret, skip, rng, std}  on entry; skip = ext+0xe4
//   {ev:"cityx", ext, rng, std}            on exit
// Writes <tmp>/m2oracle-<pid>-terrain13.jsonl.
'use strict';
const dir = Process.getTmpDir ? Process.getTmpDir() : '.';
const out = new File(dir + '/m2oracle-' + Process.id + '-terrain13.jsonl', 'w');
let buf = [];
const log = (o) => buf.push(JSON.stringify(o));
setInterval(() => { if (buf.length) { out.write(buf.join('\n') + '\n'); out.flush(); buf = []; } }, 500);
const scn = Process.getModuleByName('scene.dll');
const s = (va) => scn.base.add(va - 0x10000000);
const u = (p) => p.readU32();
const us = (p, n) => { const a = []; for (let i = 0; i < n; i++) a.push(p.add(4 * i).readU32()); return a; };
const hex = (p) => '0x' + p.toString(16);
const rngVar = Process.getModuleByName('gembase.dll').getExportByName('?randomizer@xRnd@@3PAVeRandomizer@1@A');
const rng = () => { const r = rngVar.readPointer(); return [u(r), u(r.add(4))]; };
const stdRng = () => { const r = ptr(0x87d07c).readPointer(); return [u(r), u(r.add(4))]; };
let quants = null;
Interceptor.attach(scn.getExportByName('?NextQuant@eQuantControl@xScene@@QAEXXZ'), { onEnter() { quants = this.context.ecx; } });
const now = () => { try { return quants ? quants.add(0x40).readU32() : -1; } catch (e) { return -1; } };
function vec(obj, size) {
  const b = obj.add(4).readPointer(), e = obj.add(8).readPointer();
  if (b.isNull()) return [b, 0];
  return [b, e.sub(b).toUInt32() / size];
}
const free = (net) => { const [b, n] = vec(net.add(0xb8), 4); return n ? us(b, n) : []; };
function owned(net) {
  const slots = u(net.add(0x5c));
  const [ob, on] = vec(net.add(0xa8), 0x54);
  const r = [];
  for (let i = 0; i < on; i++) {
    const o = ob.add(i * 0x54);
    const flags = o.add(0x52).readU8();
    if (flags & 8) r.push([i, flags, us(o.add(0x38), 4), us(o.add(8), slots)]);
  }
  return [r, on];
}
let inT = null;
Interceptor.attach(s(0x100fa1c0), {
  onEnter() {
    const net = this.context.ecx;
    inT = net;
    this.net = net;
    const b = net.add(0xf8).readPointer(), e = net.add(0xfc).readPointer();
    const boxes = [];
    if (!b.isNull()) for (let p = b; p.compare(e) < 0 && boxes.length < 64; p = p.add(16)) boxes.push(us(p, 4));
    const [obs, n] = owned(net);
    log({ ev: 'tq', t: now(), net: hex(net), r: us(net.add(0x20), 2), boxes, n, obs, free: free(net), rng: rng() });
  },
  onLeave() {
    const net = this.net;
    inT = null;
    const [, n] = vec(net.add(0xa8), 0x54);
    log({ ev: 'tdone', t: now(), net: hex(net), n, free: free(net), rng: rng() });
  },
});
Interceptor.attach(s(0x100f7c80), {
  onEnter(a) {
    const net = this.context.ecx;
    if (inT === null || !net.equals(inT)) return;
    const i = a[1].toInt32();
    const o = net.add(0xac).readPointer().add(i * 0x54);
    log({ ev: 'trm', net: hex(net), index: i, bbox: i >= 0 ? us(o.add(0x38), 4) : null });
  },
});
Interceptor.attach(s(0x100f96f0), {
  onEnter(a) {
    const net = this.context.ecx;
    this.net = (inT !== null && net.equals(inT)) ? net : null;
    if (!this.net) return;
    this.r = { ev: 'tins', net: hex(net), raw: us(a[0].add(4), 8), costs: us(a[1], 8), clone: a[2].toInt32() & 0xff };
  },
  onLeave() {
    if (!this.net) return;
    const net = this.net, r = this.r;
    const i = net.add(200).readS32();
    r.index = i;
    if (i >= 0) { const o = net.add(0xac).readPointer().add(i * 0x54); r.bbox = us(o.add(0x38), 4); r.flags = o.add(0x52).readU8(); }
    log(r);
  },
});
Interceptor.attach(ptr(0x546e00), {
  onEnter() {
    this.x = this.context.ecx;
    log({ ev: 'city', t: now(), ext: hex(this.x), ret: hex(this.returnAddress), skip: this.x.add(0xe4).readU8(), rng: rng(), std: stdRng() });
  },
  onLeave() { log({ ev: 'cityx', t: now(), ext: hex(this.x), rng: rng(), std: stdRng() }); },
});
log({ ev: 'start', scene: hex(scn.base) });
