// Record the lords: what a campaign mission's end keeps and what a summon
// in the Hall of Lords pays and puts where. Only reads memory.
//
// Hooks [O, REA decompile]:
//   0x62e1c0  mission-end commit (re-captures the living lords through
//             0x71f6e0, then the selected hero under the mission's name)
//   0x71f6e0  capture of one lord
//   0x4d9940  a lord's price (level, hire price; x87 return read as ST0 is
//             not possible here, so the kingdom gold before and after the
//             summon is logged instead)
//   0x4d9a00  the affordability check
//   0x5c0400  SummonSelectedLord
//   0x4da040  the lord's spawn (its unit, position and facing on leave)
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
log({ ev: 'loaded', t: now() });
send({ lords: 'recording' });
