// Keep the game silent without touching Windows' mixer settings (which
// Windows remembers per program): every audio path the game has is
// silenced inside the process.
//  * Miles (mss32.dll, the game's sound and music): the digital driver's
//    master level is forced to 0 (AIL_set_digital_master_volume_level is
//    rewritten to 0.0 on every call, and set to 0 on the open driver).
//  * DirectSound (rk_theora.dll's movie sound, and Miles if it mixes into
//    a DirectSound buffer): IDirectSoundBuffer::Unlock (vtable slot 19)
//    zeroes the bytes the caller wrote before they are handed back.
//  * waveOut (winmm): waveOutWrite zeroes the buffer before it is queued.
// The game's own timing is unchanged (buffers still play, as silence).
// Load right after sandbox.js, before background.js (the game waits at
// its launcher until background.js answers, so nothing has sounded yet).
// Writes <tmp>/m2oracle-<pid>-mute.log once a second with the counts.
'use strict';
const dir = Process.getTmpDir ? Process.getTmpDir() : '.';
const log = new File(dir + '/m2oracle-' + Process.id + '-mute.log', 'w');
const st = { mss: 0, mssDriver: 0, unlock: 0, unlockBytes: 0, wave: 0, dsound: 0, buffers: 0 };
const done = {};
const hookedVt = new Set();

function exp(m, names) {
  for (const n of names) {
    const p = m.findExportByName(n);
    if (p) return p;
  }
  return null;
}

function zero(p, n) {
  if (!p.isNull() && n > 0 && n < 0x4000000) {
    p.writeByteArray(new Uint8Array(n));
    st.unlockBytes += n;
  }
}

function hookBuffer(buf) {
  if (buf.isNull()) return;
  st.buffers++;
  const vt = buf.readPointer();
  const unlock = vt.add(19 * 4).readPointer();
  const key = unlock.toString();
  if (hookedVt.has(key)) return;
  hookedVt.add(key);
  Interceptor.attach(unlock, {
    onEnter(a) {
      st.unlock++;
      zero(a[1], a[2].toUInt32());
      zero(a[3], a[4].toUInt32());
    },
  });
}

function hookDsound(ds) {
  if (ds.isNull()) return;
  const create = ds.readPointer().add(3 * 4).readPointer();
  const key = 'cb' + create;
  if (hookedVt.has(key)) return;
  hookedVt.add(key);
  Interceptor.attach(create, {
    onEnter(a) { this.pp = a[2]; },
    onLeave(rv) { if (rv.toInt32() === 0) { try { hookBuffer(this.pp.readPointer()); } catch (e) {} } },
  });
}

function tryMss() {
  if (done.mss) return;
  const m = Process.findModuleByName('mss32.dll');
  if (!m) return;
  const set = exp(m, ['_AIL_set_digital_master_volume_level@8', 'AIL_set_digital_master_volume_level']);
  const prim = exp(m, ['_AIL_primary_digital_driver@4', 'AIL_primary_digital_driver']);
  const open = exp(m, ['_AIL_open_digital_driver@16', 'AIL_open_digital_driver']);
  if (!set) return;
  done.mss = true;
  // F32 level is the second stdcall argument: 0.0f has all bits clear.
  Interceptor.attach(set, { onEnter(a) { a[1] = ptr(0); st.mss++; } });
  const setLevel = new NativeFunction(set, 'void', ['pointer', 'float'], 'stdcall');
  const primary = prim ? new NativeFunction(prim, 'pointer', ['pointer'], 'stdcall') : null;
  if (open) {
    Interceptor.attach(open, { onLeave(rv) { if (!rv.isNull()) { setLevel(rv, 0); st.mssDriver++; } } });
  }
  // A driver opened before the hooks: the primary one gets level 0 now and
  // on every tick.
  setInterval(() => {
    try { const d = primary ? primary(ptr(0)) : ptr(0); if (!d.isNull()) setLevel(d, 0); } catch (e) {}
  }, 250);
}

function tryDsound() {
  if (done.ds) return;
  const m = Process.findModuleByName('dsound.dll');
  if (!m) return;
  done.ds = true;
  for (const n of ['DirectSoundCreate', 'DirectSoundCreate8']) {
    const p = m.findExportByName(n);
    if (!p) continue;
    Interceptor.attach(p, {
      onEnter(a) { this.pp = a[1]; },
      onLeave(rv) { if (rv.toInt32() === 0) { st.dsound++; try { hookDsound(this.pp.readPointer()); } catch (e) {} } },
    });
  }
}

function tryWave() {
  if (done.wave) return;
  const m = Process.findModuleByName('winmm.dll');
  if (!m) return;
  const p = m.findExportByName('waveOutWrite');
  if (!p) return;
  done.wave = true;
  Interceptor.attach(p, {
    onEnter(a) {
      try { st.wave++; zero(a[1].readPointer(), a[1].add(4).readU32()); } catch (e) {}
    },
  });
}

function tick() {
  tryMss();
  tryDsound();
  tryWave();
}
tick();
setInterval(tick, 100);
setInterval(() => {
  log.write(JSON.stringify(Object.assign({ hooks: Object.keys(done) }, st)) + '\n');
  log.flush();
}, 1000);
send({ mute: 'armed', hooks: Object.keys(done) });
