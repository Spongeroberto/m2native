// Log every script text the game compiles (xScript::LoadAtom, script.dll)
// with the index its root atom takes in its collection (eAtom +0x1c, set
// by eCollection::AtomAdd 0x10017ec0), for checking orignodes.rs: the
// triggers' action lists and conditions of a mission are compiled at its
// load (scene.dll 0x100d63b0 / 0x100d6ab0). Load before the mission
// starts (before startmission.js). Log: <tmp>/m2oracle-<pid>-loadatom.log,
// one `index collection text` line per call.
'use strict';
const sc = Process.getModuleByName('script.dll');
const log = [];

function readStd(s) {
  try {
    const cap = s.add(0x18).readU32();
    return (cap >= 16 ? s.add(4).readPointer() : s.add(4)).readCString();
  } catch (e) {
    return '?';
  }
}

Interceptor.attach(sc.getExportByName('?LoadAtom@xScript@@YAPAVeAtom@1@ABVstring@@PAV3@@Z'), {
  onEnter(a) {
    this.text = readStd(a[0]);
    this.coll = a[1];
  },
  onLeave(r) {
    let idx = '?';
    try { if (!r.isNull()) idx = r.add(0x1c).readU32(); } catch (e) {}
    log.push(idx + ' ' + this.coll + ' ' + String(this.text).replace(/[\r\n]+/g, ' '));
  },
});

const f = new File((Process.getTmpDir ? Process.getTmpDir() : '.') + '/m2oracle-' + Process.id + '-loadatom.log', 'w');
setInterval(() => { if (log.length) { f.write(log.splice(0).join('\n') + '\n'); f.flush(); } }, 500);
