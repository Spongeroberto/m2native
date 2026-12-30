// When entities enter and leave the path networks (scene.dll, REA
// decompiles scene-zones/*): eZones::Spawn 0x100981c0, OnPnetInside
// 0x10096db0, EnableObstacles 0x100975c0 (thiscall on the eZones extender,
// +0x14 the entity, +0xdf the pnet flags: 1 inside, 8 obstacles off, 0x10
// stationary) and xNetwork::InsertObstacle 0x100fab60 / RemoveObstacle
// (every call). Entry/exit hooks only, reads memory
// only. Writes <tmp>/m2oracle-<pid>-pnetin.jsonl:
//   {ev:"spawn"|"pnet"|"enobs", t, z, e, name, b6, df0, df1, on?, n0, n1}
// n0/n1: obstacle count of the first network seen (vector +0xa8) before
// and after.
'use strict';
const dir = Process.getTmpDir ? Process.getTmpDir() : '.';
const out = new File(dir + '/m2oracle-' + Process.id + '-pnetin.jsonl', 'w');
let buf = [];
setInterval(() => { if (buf.length) { out.write(buf.join('\n') + '\n'); out.flush(); buf = []; } }, 500);
const scn = Process.getModuleByName('scene.dll');
const s = (va) => scn.base.add(va - 0x10000000);
let quants = null;
Interceptor.attach(scn.getExportByName('?NextQuant@eQuantControl@xScene@@QAEXXZ'), { onEnter() { quants = this.context.ecx; } });
const now = () => { try { return quants ? quants.add(0x40).readU32() : -1; } catch (e) { return -1; } };
const nameOf = (e) => { try { const p = e.add(0x84); return (p.add(0x18).readU32() >= 16 ? p.add(4).readPointer() : p.add(4)).readCString(); } catch (x) { return null; } };
let net = null;
const count = () => { try { if (!net) return -1; const b = net.add(0xac).readPointer(), e = net.add(0xb0).readPointer(); return b.isNull() ? 0 : e.sub(b).toUInt32() / 0x54; } catch (x) { return -1; } };
Interceptor.attach(s(0x100f9fa0), { onEnter() { if (!net) net = this.context.ecx; } });
function hook(va, ev, withArg) {
  Interceptor.attach(s(va), {
    onEnter(a) {
      const z = this.context.ecx;
      this.z = z;
      const e = z.add(0x14).readPointer();
      this.r = { ev, t: now(), z: z.toString(), e: e.toString(), name: nameOf(e), b6: e.add(0xb6).readU8(), df0: z.add(0xdf).readU8(), n0: count() };
      if (withArg) this.r.on = a[0].toInt32() & 0xff;
    },
    onLeave() { this.r.df1 = this.z.add(0xdf).readU8(); this.r.n1 = count(); buf.push(JSON.stringify(this.r)); },
  });
}
hook(0x100981c0, 'spawn', false);
hook(0x10096db0, 'pnet', false);
hook(0x100975c0, 'enobs', true);
// xNetwork::InsertObstacle 0x100fab60 (cdecl: bounding object, entity, id;
// returns the obstacle index) and RemoveObstacle 0x100f7f80 (cdecl:
// bounding object, index): {ev:"ins", t, e, name, ret, n0, n1},
// {ev:"rm", t, idx, n0, n1}.
Interceptor.attach(s(0x100fab60), {
  onEnter(a) { const e = a[1]; this.r = { ev: 'ins', t: now(), e: e.toString(), name: e.isNull() ? null : nameOf(e), n0: count() }; },
  onLeave(r) { this.r.ret = r.toInt32(); this.r.n1 = count(); buf.push(JSON.stringify(this.r)); },
});
Interceptor.attach(s(0x100f7f80), {
  onEnter(a) { this.r = { ev: 'rm', t: now(), idx: a[1].toInt32(), n0: count() }; },
  onLeave() { this.r.n1 = count(); buf.push(JSON.stringify(this.r)); },
});
buf.push(JSON.stringify({ ev: 'start', scene: scn.base.toString() }));
