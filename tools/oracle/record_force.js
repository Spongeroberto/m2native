// Who forces a behaviour's first update (docs/gaps.md row 105): every
// Game::AI::Behaviour notify 0x30 (force, 0x4b7116 sets +0x31) and 0x32,
// and each behaviour's first quants (notify 9) with its is_start (+0x30)
// and is_force (+0x31) on entry, the owner's name, the synced counter and
// a fuzzy backtrace. Hooks Behaviour::OnNotify 0x4b6980 (thiscall, ECX =
// the extender, one argument: the eNotify) [O, REA pseudocode]. Load before the mission starts (after
// background.js). Only reads memory.
//
// Writes <tmp>/m2oracle-<pid>-force.jsonl:
//   {ev:"n", id, t, c, beh, name, start, force, bt}
//   {ev:"pick", t, c, ecx, bt}                  the first clip picks
// At most QUANTS quant notifies per behaviour and LIMIT lines in all.
'use strict';
const LIMIT = 4000;
const QUANTS = 3;
const dir = Process.getTmpDir ? Process.getTmpDir() : '.';
const out = new File(dir + '/m2oracle-' + Process.id + '-force.jsonl', 'w');
let lines = 0;
const write = (o) => { if (lines++ < LIMIT) out.write(JSON.stringify(o) + '\n'); };
setInterval(() => out.flush(), 1000);
const nowPtr = ptr(0x87d090);
const now = () => { try { const q = nowPtr.readPointer(); return q.isNull() ? -1 : q.readU32(); } catch (e) { return -1; } };
const gem = Process.getModuleByName('gembase.dll');
const RP = gem.findExportByName('?randomizer@xRnd@@3PAVeRandomizer@1@A') || ptr(0x87d0d0).readPointer();
const synced = RP.add(0x550);
const count = () => synced.add(4).readU32();
const exe = Process.getModuleByName('Majesty2.exe');
const x = (va) => exe.base.add(va - 0x400000);
const where = (p) => { const m = Process.findModuleByAddress(p); return m ? m.name.replace('.dll', '').replace('.exe', '') + ':' + p.sub(m.base).add(m.name === 'Majesty2.exe' ? 0x400000 : 0x10000000).toString(16) : p.toString(); };
const stdString = (p) => { try { return (p.add(0x18).readU32() >= 16 ? p.add(4).readPointer() : p.add(4)).readCString(); } catch (e) { return null; } };
const scn = Process.getModuleByName('scene.dll');
// eExtender::Owner (scene.dll export), as record_bldrows.js finds it.
const ownerExp = scn.enumerateExports().find((e) => e.name.indexOf('Owner@eExtender@xEntity') >= 0);
const ownerFn = ownerExp ? new NativeFunction(ownerExp.address, 'pointer', ['pointer'], 'thiscall', { exceptions: 'propagate' }) : null;
const owner = (b) => (ownerFn ? ownerFn(b) : ptr(0));
// eNotify::operator unsigned long (scene.dll export): the notify id, as
// 0x4b6980 reads it [O, REA pseudocode].
const idExp = scn.enumerateExports().find((e) => e.name.indexOf('??BeNotify@xEntity@@') === 0);
const notifyId = new NativeFunction(idExp.address, 'uint32', ['pointer'], 'thiscall', { exceptions: 'propagate' });
const seen = new Map();
write({ ev: 'start', frida: Frida.version, c: count() });
out.flush();
Interceptor.attach(x(0x4b6980), {
  onEnter(a) {
    let id;
    try { id = notifyId(a[0]); } catch (e) { return; }
    if (id !== 9 && id !== 0x30 && id !== 0x32) return;
    const b = this.context.ecx;
    if (id === 9) {
      const k = b.toString();
      const n = (seen.get(k) || 0) + 1;
      seen.set(k, n);
      if (n > QUANTS) return;
    }
    let name = null;
    try { const o = owner(b); name = o.isNull() ? null : stdString(o.add(0x84)); } catch (e) {}
    const bt = Thread.backtrace(this.context, Backtracer.FUZZY).slice(0, 6).map(where);
    write({ ev: 'n', id, t: now(), c: count(), beh: b.toString(), name, start: b.add(0x30).readU8(), force: b.add(0x31).readU8(), bt });
  },
});
// The first PICKS clip picks (0x4c87b0, StartAnim's weighted draw), with
// a backtrace, to see which state starts at a unit's first quant.
const PICKS = 60;
let picks = 0;
Interceptor.attach(x(0x4c87b0), {
  onEnter() {
    if (picks++ >= PICKS) return;
    const bt = Thread.backtrace(this.context, Backtracer.FUZZY).slice(0, 8).map(where);
    write({ ev: 'pick', t: now(), c: count(), ecx: this.context.ecx.toString(), bt });
  },
});
send({ record_force: true });
