// Record every sound the game starts: audio.dll's
// xAudio::xSound::eManager::Alloc (0x1000caf0) with the resource name, the
// flags (1 play, 4 ambient/2-D, 2 loop), the position and the first
// Majesty2.exe return addresses on the stack (0x67a8xx = the desc player,
// 0x67d8xx = the ask queue; the next frames name the raiser, e.g. 0x4e21f0
// for hits). Also logs Ask (0x680390) attempts with their event tag.
// Lines of <tmp>/m2oracle-<pid>-sound.jsonl:
//   {ev:"alloc", now, name, flags, pos:[x,y,z], h, exe:[ret...]}
//   {ev:"ask", now, args, unit, name, pos, eye, tag, std, std_after} (see below)
// Load in GameStateLevel (after unpause.js). Reads memory only.
'use strict';
const MAX = 200000;
const dir = Process.getTmpDir ? Process.getTmpDir() : '.';
const out = new File(dir + '/m2oracle-' + Process.id + '-sound.jsonl', 'w');
const now = () => { try { return ptr(0x87d090).readPointer().readU32(); } catch (e) { return -1; } };
const exe = Process.getModuleByName('Majesty2.exe');
const au = Process.getModuleByName('audio.dll');
let n = 0;
function stdString(s) {
  try { return (s.add(0x18).readU32() >= 16 ? s.add(4).readPointer() : s.add(4)).readCString(); } catch (e) { return null; }
}
// eName<eResourceNameTag>: try the string at +0, then a pointer to one.
function nameOf(p) {
  const a = stdString(p);
  if (a && /^[\x20-\x7e]+$/.test(a)) return a;
  try { const b = stdString(p.readPointer()); if (b) return b; } catch (e) {}
  try { return p.readPointer().readCString(); } catch (e) { return null; }
}
const alloc = au.getExportByName('?Alloc@eManager@xSound@xAudio@@QAE?ATeHandle@23@ABV?$eName@W4eResourceNameTag@xIo@@@xIo@@KABUVec3@@@Z');
Interceptor.attach(alloc, {
  onEnter(a) {
    // thiscall with a hidden return slot: a[0] = &handle, a[1] = name, a[2] = flags, a[3] = &pos
    this.ret = a[0];
    this.rec = { ev: 'alloc', now: now(), name: nameOf(a[1]), flags: a[2].toUInt32() };
    try { const p = a[3]; this.rec.pos = [p.readFloat(), p.add(4).readFloat(), p.add(8).readFloat()]; } catch (e) {}
    const bt = Thread.backtrace(this.context, Backtracer.FUZZY).filter((r) => r.compare(exe.base) >= 0 && r.compare(exe.base.add(exe.size)) < 0);
    this.rec.exe = bt.slice(0, 4).map((r) => r.toString());
  },
  onLeave() {
    if (n++ >= MAX) return;
    try { this.rec.h = this.ret.readU32(); } catch (e) {}
    out.write(JSON.stringify(this.rec) + '\n');
    out.flush();
  },
});
// Ask 0x680390 (thiscall on the ask manager; param_1 the unit entity,
// position at +0x54, param_2 the event tag, refcount at +0x28 [O, REA]).
// With the camera position (xRender::cameraPerspective, eCamera::Position)
// and xRnd::std (gembase.dll, [state, counter]) before and after, so the
// port's ask logic can be replayed draw for draw:
//   {ev:"ask", now, args, unit, name, pos, eye, tag, std, std_after}
const gb = Process.getModuleByName('gembase.dll');
const stdRnd = gb.getExportByName('?std@xRnd@@3VeRandomizer@1@A');
const rd = Process.getModuleByName('render.dll');
const camVar = rd.getExportByName('?cameraPerspective@xRender@@3PAVeCamera@1@A');
const camPos = new NativeFunction(rd.getExportByName('?Position@eCamera@xRender@@QBEABUVec3@@XZ'), 'pointer', ['pointer'], 'thiscall');
const v3 = (p) => [p.readFloat(), p.add(4).readFloat(), p.add(8).readFloat()];
const stdState = () => [stdRnd.readU32(), stdRnd.add(4).readU32()];
// Tag text: try a std::string at +0 and +4, then a C string pointer.
function tagText(t) {
  for (const off of [0, 4]) { const s = stdString(t.add(off)); if (s && /^[a-z_]+$/.test(s)) return s; }
  try { const s = t.readPointer().readCString(); if (s && /^[a-z_]+$/.test(s)) return s; } catch (e) {}
  return null;
}
Interceptor.attach(ptr(0x680390), {
  onEnter(a) {
    this.skip = n++ >= MAX;
    if (this.skip) return;
    const rec = { ev: 'ask', now: now(), args: [this.context.ecx, a[0], a[1]].map((x) => x.toString()) };
    try { rec.unit = a[0].toString(); rec.name = stdString(a[0].add(0x84)); rec.pos = v3(a[0].add(0x54)); } catch (e) {}
    try { rec.tag = tagText(a[1]); } catch (e) {}
    // The event's index in the ask table: the cached tags 0xad0a38..0xad0a80,
    // one dword each in 0x67d9e0's order (the port's ASK_EVENTS) [O].
    for (let i = 0; i < 19; i++) { const slot = ptr(0xad0a38 + 4 * i); try { if (slot.equals(a[1]) || slot.readPointer().equals(a[1])) { rec.event = i; break; } } catch (e) {} }
    try { const c = camVar.readPointer(); if (!c.isNull()) rec.eye = v3(camPos(c)); } catch (e) {}
    rec.std = stdState();
    this.rec = rec;
  },
  onLeave() {
    if (this.skip) return;
    this.rec.std_after = stdState();
    out.write(JSON.stringify(this.rec) + '\n');
    out.flush();
  },
});
// Miles streams (music, briefing voice): AIL_open_stream(dig, filename,
// stream_mem) with the file name, and the stream starts/closes.
//   {ev:"stream", now, file, h}  {ev:"stream_start"|"stream_close", now, h}
(() => {
  const m = Process.findModuleByName('mss32.dll');
  if (!m) return;
  const f = (names) => names.map((x) => m.findExportByName(x)).find((p) => p);
  const open = f(['_AIL_open_stream@12', 'AIL_open_stream']);
  if (open) {
    Interceptor.attach(open, {
      onEnter(a) { try { this.file = a[1].readCString(); } catch (e) { this.file = null; } },
      onLeave(rv) { if (n++ < MAX) { out.write(JSON.stringify({ ev: 'stream', now: now(), file: this.file, h: rv.toString() }) + '\n'); out.flush(); } },
    });
  }
  for (const [ev, names] of [['stream_start', ['_AIL_start_stream@4', 'AIL_start_stream']], ['stream_close', ['_AIL_close_stream@4', 'AIL_close_stream']]]) {
    const p = f(names);
    if (p) Interceptor.attach(p, { onEnter(a) { if (n++ < MAX) { out.write(JSON.stringify({ ev, now: now(), h: a[0].toString() }) + '\n'); out.flush(); } } });
  }
})();
send({ sound_recorder: dir + '/m2oracle-' + Process.id + '-sound.jsonl' });
