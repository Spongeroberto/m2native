// Track units by name once a game second: position and health, to compare
// a mission's movement and fights with the port (12_tradepost's caravan,
// gaps rows 194/197). Load in GameStateLevel; set NAMES below. Only reads
// memory. Units are seen through 0x4ebb90 (as exec.js does); health is the
// Health extender (static index 0xa0f118, current +0x1c, max +0x24).
// Writes <tmp>/m2oracle-<pid>-track.jsonl: {t, e, name, pos, hp}.
'use strict';
const NAMES = /^(caravan|hero_|undead_)/;
const dir = Process.getTmpDir ? Process.getTmpDir() : '.';
const out = new File(dir + '/m2oracle-' + Process.id + '-track.jsonl', 'w');
const sc = Process.getModuleByName('scene.dll');
function stdString(s) { try { return (s.add(0x18).readU32() >= 16 ? s.add(4).readPointer() : s.add(4)).readCString(); } catch (e) { return null; } }
const nameOf = (e) => { try { return stdString(e.add(0x84)); } catch (x) { return null; } };
function ext(e, idxAddr) {
  const t = e.add(0xa0).readPointer();
  if (t.isNull()) return ptr(0);
  const b = t.add(0x14).readPointer(), end = t.add(0x18).readPointer();
  const i = ptr(idxAddr).readU32();
  if (b.isNull() || i >= end.sub(b).toInt32() >> 2) return ptr(0);
  return b.add(4 * i).readPointer();
}
const units = new Map();
Interceptor.attach(ptr(0x4ebb90), { onEnter() { try { const o = this.context.ecx.add(0x14).readPointer(); if (!units.has(o.toString()) && NAMES.test(nameOf(o) || '')) units.set(o.toString(), o); } catch (e) {} } });
let last = -1;
Interceptor.attach(sc.getExportByName('?NextQuant@eQuantControl@xScene@@QAEXXZ'), { onEnter() { this.qc = this.context.ecx; }, onLeave() {
  let t; try { t = this.qc.add(0x40).readU32(); } catch (e) { return; }
  if (Math.floor(t / 1000) === last) return; last = Math.floor(t / 1000);
  for (const [k, e] of units) {
    try {
      const h = ext(e, 0xa0f118); const hp = h.isNull() ? null : h.add(0x1c).readFloat();
      out.write(JSON.stringify({ t, e: k, name: nameOf(e), pos: [e.add(0x54).readFloat(), e.add(0x58).readFloat()], hp }) + '\n');
      if (hp !== null && hp <= 0) units.delete(k);
    } catch (x) { units.delete(k); }
  }
  out.flush();
} });
send({ track: 'recording' });
