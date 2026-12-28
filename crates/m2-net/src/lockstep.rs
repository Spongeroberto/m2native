//! Deterministic lockstep sessions on top of the links.
//!
//! New in m2native: m2online carried the original game's own LAN protocol, while the
//! native engine runs the same deterministic simulation ([`m2-sim`]) on every machine
//! and only exchanges player commands.
//!
//! The game's host (the player who created it, as in Majesty 2's LAN mode) is the
//! authority. Players send their commands for tick `T + delay` to the host when they
//! start running tick `T`; the host seals tick `T` once it has every player's input
//! for it, or at the latest [`SessionConfig::seal_slack`] after the tick is due, and
//! sends the sealed [`Frame`] to everyone. Every player, the host included, runs
//! exactly the sealed frames, in order. A player whose input comes too late does not
//! hold the others up: its commands go into the first tick not yet sealed (**late
//! commands**, below), and it catches up on the frames it is behind. Joins happen
//! in the lobby; a player who leaves or drops out during the game is listed in the
//! frame from which on its input is missing, so every simulation removes it at the
//! same tick. Players report a hash of their state after a tick; the host compares
//! them with its own, sends its own to everyone, and a mismatch is reported to all.
//!
//! Messages travel on the endpoint's [`SESSION`] channel (reliable, ordered):
//!
//! ```text
//! HELLO   0x01 c->h "M2LS" version:u16 name:str8 password:str8 build:str8
//! WELCOME 0x02 h->c slot:u8 tick_ms:u16 delay:u16 max_players:u8
//! REJECT  0x03 h->c reason:str8
//! ROSTER  0x04 h->* n:u8 (slot:u8 peer:u64 name:str8)*
//! START   0x05 h->* seed:u64 tick_ms:u16 delay:u16 settings:bytes32 roster
//! INPUT   0x06 c->h tick:u32 n:u16 (len:u16 command)*
//! FRAME   0x07 h->* tick:u32 n:u8 (slot:u8 m:u16 (len:u16 command)*)* left:u8 (slot:u8 reason:str8)*
//! HASH    0x08 *    tick:u32 hash:u64
//! DESYNC  0x09 h->* tick:u32 n:u8 slot*
//! LEAVE   0x0a *    reason:str8
//! CUSTOM  0x0b *    from:u8 data:bytes32      (lobby chat, settings; relayed by the host)
//! SYNCWAIT 0x0c h->* tick:u32                  (the host holds the game for a restore)
//! RESTORE 0x0d h->* tick:u32 total:u32 offset:u32 data:bytes32 (the host's state, in parts)
//! RESTORED 0x0e c->h tick:u32                  (the state is loaded)
//! ALIVE   0x0f c->h                            (busy, no INPUT for a while; optional)
//! ```
//!
//! **Sync restore** (after the original's GameStateConfirmSyncRestore): on a
//! desync the host may hold the game ([`Session::hold_for_restore`]): it seals no
//! more ticks and tells everyone (SYNCWAIT). Once it has run every sealed tick it
//! sends its state ([`Session::send_restore`]); every player loads it, says so
//! ([`Session::restored`]), and when all have, the host goes on sealing from the
//! next tick. Inputs given for the `input_delay` ticks after the restore that did
//! not reach the host count as empty.
//!
//! **Late commands**: the host never loses a command. One that reaches it for a tick
//! already sealed goes into the first tick not sealed yet (after any of the same
//! player's commands already placed there, so a player's commands keep their order;
//! past [`MAX_COMMANDS_PER_TICK`] or [`MAX_INPUT_BYTES`] in one tick, into the next).
//! A sealed frame is authoritative: it carries exactly the commands that run in it,
//! so every machine runs a late command at the same tick. The host only waits
//! (without a deadline) for its own input, which its application gives as it runs
//! the frames. A player the host hears no input from for
//! [`SessionConfig::stall_timeout`] is dropped; the game does not wait for it
//! meanwhile. A player busy for a while without taking frames (saving, a long
//! load) but still polling its session sends ALIVE every [`ALIVE_EVERY`], which
//! the host counts as heard. Hosts before ALIVE ignore it (unknown messages are
//! skipped), so the protocol version is unchanged.
//!
//! [`Session`] is sans-IO like the endpoint: feed it link events and messages
//! ([`Session::pump`] does that for an [`Endpoint`]) and it sends through a [`Link`].
//!
//! [`m2-sim`]: ../../m2_sim/index.html

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::endpoint::{Endpoint, Event as NetEvent, PeerId, SESSION};
use crate::util::{put_str_max, Rd};

pub const MAGIC: &[u8; 4] = b"M2LS";
pub const VERSION: u16 = 1;

const HELLO: u8 = 0x01;
const WELCOME: u8 = 0x02;
const REJECT: u8 = 0x03;
const ROSTER: u8 = 0x04;
const START: u8 = 0x05;
const INPUT: u8 = 0x06;
const FRAME: u8 = 0x07;
const HASH: u8 = 0x08;
const DESYNC: u8 = 0x09;
const LEAVE: u8 = 0x0a;
const CUSTOM: u8 = 0x0b;
const SYNCWAIT: u8 = 0x0c;
const RESTORE: u8 = 0x0d;
const RESTORED: u8 = 0x0e;
const ALIVE: u8 = 0x0f;
/// A running player that has sent no INPUT for this long (busy, not taking
/// frames) tells the host it is still there.
pub const ALIVE_EVERY: Duration = Duration::from_secs(1);
/// A restored state travels in parts of this size.
const RESTORE_PART: usize = 256 * 1024;

/// Largest single command.
pub const MAX_COMMAND: usize = u16::MAX as usize;
/// Most commands one player can give in one tick.
pub const MAX_COMMANDS_PER_TICK: usize = 1024;
/// Hashes are kept for this many ticks.
const HASH_HISTORY: u32 = 1024;
/// Most bytes of commands one player can give in one tick; a player who sends
/// more is removed from the game (at a sealed tick, the same on every machine).
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
/// What a player may send through the host to everyone (CUSTOM: lobby chat and
/// settings), in bytes a second and the burst; each message counts at least
/// [`CUSTOM_MIN_COST`] bytes. A player over it is removed.
pub const CUSTOM_RATE: f64 = 256.0 * 1024.0;
pub const CUSTOM_BURST: f64 = 4.0 * 1024.0 * 1024.0;
pub const CUSTOM_MIN_COST: usize = 256;

/// A player's place in the game; the host is slot 0.
pub type Slot = u8;

/// How a session sends its messages.
pub trait Link {
    /// Send on the session channel; false if the player is not reachable.
    fn send_session(&mut self, to: PeerId, msg: &[u8]) -> bool;
}

impl Link for Endpoint {
    fn send_session(&mut self, to: PeerId, msg: &[u8]) -> bool {
        self.send(to, SESSION, msg).is_ok()
    }
}

#[derive(Clone, Debug)]
pub struct SessionConfig {
    /// Simulation step.
    pub tick: Duration,
    /// Ticks between giving a command and running it; covers the round trip to the
    /// host (with 50 ms ticks, 4 ticks = 200 ms).
    pub input_delay: u32,
    pub max_players: u8,
    /// A player the host hears no input from for this long is dropped from the
    /// game (the game goes on meanwhile, without its input).
    pub stall_timeout: Duration,
    /// How long after a tick is due the host waits for players' input for it
    /// before sealing it without them; their commands then run at a later tick.
    /// A command is on time when it reaches the host within
    /// `input_delay * tick + seal_slack` of being given (200 + 100 ms by default).
    pub seal_slack: Duration,
    /// Only players with the same build string can join (game version and data).
    pub build: String,
    /// Empty: no password.
    pub password: String,
}

impl Default for SessionConfig {
    fn default() -> Self {
        SessionConfig {
            tick: Duration::from_millis(50),
            input_delay: 4,
            max_players: 8,
            stall_timeout: Duration::from_secs(20),
            seal_slack: Duration::from_millis(100),
            build: String::new(),
            password: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    pub slot: Slot,
    pub peer: PeerId,
    pub name: String,
}

/// One sealed tick: every player's commands for it, in slot order, and the players
/// who are gone from this tick on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub tick: u32,
    /// (slot, commands in the order the player gave them); players without commands
    /// this tick are left out.
    pub inputs: Vec<(Slot, Vec<Vec<u8>>)>,
    pub left: Vec<(Slot, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// The host accepted us.
    Joined { slot: Slot },
    /// The host turned us away.
    Rejected(String),
    RosterChanged,
    Started { seed: u64, settings: Vec<u8> },
    /// A player left the lobby (during the game, see [`Frame::left`]).
    PlayerLeft { slot: Slot, name: String, reason: String },
    /// Some players' state differs from the host's after `tick`.
    Desync { tick: u32, slots: Vec<Slot> },
    Custom { from: Slot, data: Vec<u8> },
    Ended(String),
    /// The host holds the game to restore its state after `tick`.
    SyncWait { tick: u32 },
    /// The host's state after `tick`: load it, then call [`Session::restored`].
    Restore { tick: u32, state: Vec<u8> },
    /// Host: every player has loaded the restored state; the game goes on.
    Resumed { tick: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Waiting for the host to accept us.
    Joining,
    Lobby,
    Running,
    Ended(String),
}

enum Role {
    Host(Box<HostState>),
    Client(Box<ClientState>),
}

#[derive(Default)]
struct HostState {
    by_peer: HashMap<PeerId, Slot>,
    t0: Option<Instant>,
    next_seal: u32,
    /// The commands to run at each tick (not sealed yet), by player.
    inputs: BTreeMap<(u32, Slot), Vec<Vec<u8>>>,
    /// The ticks (not sealed yet) whose input from a player has come (or counts
    /// as come, after a restore).
    got: BTreeSet<(u32, Slot)>,
    /// The tick of the last input from each player (they come in order).
    last_input: HashMap<Slot, u32>,
    /// The latest tick a player's commands were placed at: later ones go no
    /// earlier, so they keep their order.
    floor: HashMap<Slot, u32>,
    /// When the host last heard from each player (INPUT or ALIVE): the stall.
    heard: HashMap<Slot, Instant>,
    /// When the host last had an INPUT from each player: lagging players.
    input_at: HashMap<Slot, Instant>,
    active: BTreeSet<Slot>,
    leaving: Vec<(Slot, String)>,
    client_hashes: BTreeMap<u32, BTreeMap<Slot, u64>>,
    desynced: BTreeSet<u32>,
    /// A restore in progress: its tick, whether the state went out, and who
    /// has loaded it.
    restore: Option<HostRestore>,
    /// What each player may still relay to everyone ([`CUSTOM_RATE`]).
    custom_budget: HashMap<Slot, crate::limit::Bucket>,
}

impl HostState {
    /// Put a player's input for `tick` in: the tick counts as come if it is not
    /// sealed yet, and the commands run at the first tick that is not sealed,
    /// not before the player's earlier ones, and has room for them.
    fn place(&mut self, slot: Slot, tick: u32, cmds: Vec<Vec<u8>>) {
        if tick >= self.next_seal {
            self.got.insert((tick, slot));
        }
        if cmds.is_empty() {
            return;
        }
        let bytes: usize = cmds.iter().map(Vec::len).sum();
        let mut at = tick.max(self.next_seal).max(self.floor.get(&slot).copied().unwrap_or(0));
        loop {
            let fits = match self.inputs.get(&(at, slot)) {
                None => true,
                Some(v) if v.is_empty() => true,
                Some(v) => v.len() + cmds.len() <= MAX_COMMANDS_PER_TICK && v.iter().map(Vec::len).sum::<usize>() + bytes <= MAX_INPUT_BYTES,
            };
            if fits {
                break;
            }
            at += 1;
        }
        self.floor.insert(slot, at);
        self.inputs.entry((at, slot)).or_default().extend(cmds);
    }
}

struct HostRestore {
    tick: u32,
    sent: bool,
    loaded: BTreeSet<Slot>,
}

struct ClientState {
    host: PeerId,
    hello_sent: bool,
    next_expected: u32,
    host_hashes: BTreeMap<u32, u64>,
    desynced: BTreeSet<u32>,
    /// A restored state arriving: (tick, total, bytes so far).
    restore: Option<(u32, usize, Vec<u8>)>,
    /// When we last sent the host an INPUT or ALIVE.
    last_sent: Option<Instant>,
}

pub struct Session {
    role: Role,
    cfg: SessionConfig,
    local: PeerId,
    name: String,
    state: State,
    roster: BTreeMap<Slot, Player>,
    my_slot: Option<Slot>,
    frames: VecDeque<Frame>,
    pending: Vec<Vec<u8>>,
    own_hashes: BTreeMap<u32, u64>,
    outbox: Vec<(PeerId, Vec<u8>)>,
    events: Vec<SessionEvent>,
    seed: u64,
    settings: Vec<u8>,
    /// The time of the last [`Session::poll`].
    clock: Option<Instant>,
}

// ---------------------------------------------------------------- encoding

fn put_cmds(v: &mut Vec<u8>, cmds: &[Vec<u8>]) {
    v.extend_from_slice(&(cmds.len() as u16).to_be_bytes());
    for c in cmds {
        v.extend_from_slice(&(c.len() as u16).to_be_bytes());
        v.extend_from_slice(c);
    }
}

fn read_cmds(r: &mut Rd) -> Option<Vec<Vec<u8>>> {
    let n = r.u16()? as usize;
    if n > MAX_COMMANDS_PER_TICK {
        return None;
    }
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        let l = r.u16()? as usize;
        v.push(r.take(l)?.to_vec());
    }
    Some(v)
}

fn put_roster(v: &mut Vec<u8>, roster: &BTreeMap<Slot, Player>) {
    v.push(roster.len() as u8);
    for p in roster.values() {
        v.push(p.slot);
        v.extend_from_slice(&p.peer.0.to_be_bytes());
        put_str_max(v, &p.name, 32);
    }
}

fn read_roster(r: &mut Rd) -> Option<BTreeMap<Slot, Player>> {
    let n = r.u8()?;
    let mut m = BTreeMap::new();
    for _ in 0..n {
        let slot = r.u8()?;
        let peer = PeerId(r.u64()?);
        let name = r.str8()?;
        m.insert(slot, Player { slot, peer, name });
    }
    Some(m)
}

pub fn encode_frame(f: &Frame) -> Vec<u8> {
    let mut v = vec![FRAME];
    v.extend_from_slice(&f.tick.to_be_bytes());
    v.push(f.inputs.len() as u8);
    for (slot, cmds) in &f.inputs {
        v.push(*slot);
        put_cmds(&mut v, cmds);
    }
    v.push(f.left.len() as u8);
    for (slot, why) in &f.left {
        v.push(*slot);
        put_str_max(&mut v, why, 128);
    }
    v
}

pub fn decode_frame(p: &[u8]) -> Option<Frame> {
    if p.first() != Some(&FRAME) {
        return None;
    }
    let mut r = Rd(&p[1..]);
    let tick = r.u32()?;
    let n = r.u8()?;
    let mut inputs = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let slot = r.u8()?;
        inputs.push((slot, read_cmds(&mut r)?));
    }
    let nl = r.u8()?;
    let mut left = Vec::with_capacity(nl as usize);
    for _ in 0..nl {
        let slot = r.u8()?;
        left.push((slot, r.str8()?));
    }
    Some(Frame { tick, inputs, left })
}

fn msg_reason(kind: u8, reason: &str) -> Vec<u8> {
    let mut v = vec![kind];
    put_str_max(&mut v, reason, 128);
    v
}

fn msg_hash(tick: u32, hash: u64) -> Vec<u8> {
    let mut v = vec![HASH];
    v.extend_from_slice(&tick.to_be_bytes());
    v.extend_from_slice(&hash.to_be_bytes());
    v
}

// ---------------------------------------------------------------- session

impl Session {
    /// Host a game: we are slot 0, in the lobby.
    pub fn host(local: PeerId, name: &str, cfg: SessionConfig) -> Session {
        let mut s = Session::new(Role::Host(Box::default()), local, name, cfg, State::Lobby);
        s.my_slot = Some(0);
        s.roster.insert(0, Player { slot: 0, peer: local, name: name.to_string() });
        s
    }

    /// Join the game hosted by `host`. `cfg.build` and `cfg.password` are sent to the
    /// host; tick and delay come from the host.
    pub fn join(local: PeerId, name: &str, host: PeerId, cfg: SessionConfig) -> Session {
        let c = ClientState { host, hello_sent: false, next_expected: 0, host_hashes: BTreeMap::new(), desynced: BTreeSet::new(), restore: None, last_sent: None };
        Session::new(Role::Client(Box::new(c)), local, name, cfg, State::Joining)
    }

    fn new(role: Role, local: PeerId, name: &str, cfg: SessionConfig, state: State) -> Session {
        Session {
            role,
            cfg,
            local,
            name: name.to_string(),
            state,
            roster: BTreeMap::new(),
            my_slot: None,
            frames: VecDeque::new(),
            pending: Vec::new(),
            own_hashes: BTreeMap::new(),
            outbox: Vec::new(),
            events: Vec::new(),
            seed: 0,
            settings: Vec::new(),
            clock: None,
        }
    }

    pub fn is_host(&self) -> bool {
        matches!(self.role, Role::Host(_))
    }

    /// Our own player id.
    pub fn local_id(&self) -> PeerId {
        self.local
    }

    /// The host's player id.
    pub fn host_id(&self) -> PeerId {
        match &self.role {
            Role::Host(_) => self.local,
            Role::Client(c) => c.host,
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn slot(&self) -> Option<Slot> {
        self.my_slot
    }

    /// Players in the game, by slot.
    pub fn roster(&self) -> Vec<Player> {
        self.roster.values().cloned().collect()
    }

    pub fn config(&self) -> &SessionConfig {
        &self.cfg
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn settings(&self) -> &[u8] {
        &self.settings
    }

    /// What happened since the last call.
    pub fn events(&mut self) -> Vec<SessionEvent> {
        std::mem::take(&mut self.events)
    }

    fn end(&mut self, why: &str) {
        if !matches!(self.state, State::Ended(_)) {
            self.state = State::Ended(why.to_string());
            self.events.push(SessionEvent::Ended(why.to_string()));
        }
    }

    fn send(&mut self, to: PeerId, msg: Vec<u8>) {
        self.outbox.push((to, msg));
    }

    fn broadcast(&mut self, msg: &[u8]) {
        let peers: Vec<PeerId> = self.client_peers();
        for p in peers {
            self.send(p, msg.to_vec());
        }
    }

    /// Host: the other players still in the game.
    fn client_peers(&self) -> Vec<PeerId> {
        match &self.role {
            Role::Host(h) => {
                let mut v: Vec<(Slot, PeerId)> = h.by_peer.iter().map(|(p, s)| (*s, *p)).collect();
                v.sort();
                v.into_iter().map(|(_, p)| p).collect()
            }
            Role::Client(_) => Vec::new(),
        }
    }

    // ------------------------------------------------------------ inputs from the link

    /// A link to `peer` came up.
    pub fn on_connected(&mut self, peer: PeerId) {
        if let Role::Client(c) = &mut self.role {
            if peer == c.host && !c.hello_sent && self.state == State::Joining {
                c.hello_sent = true;
                let mut v = vec![HELLO];
                v.extend_from_slice(MAGIC);
                v.extend_from_slice(&VERSION.to_be_bytes());
                put_str_max(&mut v, &self.name, 32);
                put_str_max(&mut v, &self.cfg.password, 64);
                put_str_max(&mut v, &self.cfg.build, 64);
                self.send(peer, v);
            }
        }
    }

    /// The link to `peer` is gone.
    pub fn on_disconnected(&mut self, peer: PeerId) {
        match &self.role {
            Role::Client(c) => {
                if peer == c.host {
                    self.end("the host left");
                }
            }
            Role::Host(_) => self.remove_peer(peer, "connection lost"),
        }
    }

    /// A message from `from` on the session channel.
    pub fn on_message(&mut self, from: PeerId, msg: &[u8]) {
        if msg.is_empty() || matches!(self.state, State::Ended(_)) {
            return;
        }
        if self.is_host() {
            self.host_message(from, msg);
        } else {
            self.client_message(from, msg);
        }
    }

    // ------------------------------------------------------------ host

    fn host_message(&mut self, from: PeerId, msg: &[u8]) {
        let mut r = Rd(&msg[1..]);
        match msg[0] {
            HELLO => self.on_hello(from, &mut r),
            INPUT => {
                let (Some(tick), Some(cmds)) = (r.u32(), read_cmds(&mut r)) else { return };
                if cmds.iter().map(Vec::len).sum::<usize>() > MAX_INPUT_BYTES {
                    if let Some(slot) = self.slot_of(from) {
                        self.kick(slot, "sent too many commands");
                    }
                    return;
                }
                let delay = self.cfg.input_delay;
                let now = self.clock.unwrap_or_else(Instant::now);
                let Role::Host(h) = &mut self.role else { return };
                let Some(&slot) = h.by_peer.get(&from) else { return };
                // A tick already sealed is fine (a late input, see "Late commands");
                // one far ahead, or not after the player's previous input, is not.
                let sane = tick >= delay && tick < h.next_seal + 2 * delay + 64 && h.last_input.get(&slot).is_none_or(|&l| tick > l);
                if self.state == State::Running && h.active.contains(&slot) && sane {
                    h.last_input.insert(slot, tick);
                    h.heard.insert(slot, now);
                    h.input_at.insert(slot, now);
                    h.place(slot, tick, cmds);
                }
            }
            HASH => {
                let (Some(tick), Some(hash)) = (r.u32(), r.u64()) else { return };
                let Role::Host(h) = &mut self.role else { return };
                let Some(&slot) = h.by_peer.get(&from) else { return };
                // Only for ticks that were sealed and are still remembered.
                if tick >= h.next_seal || tick + HASH_HISTORY < h.next_seal {
                    return;
                }
                h.client_hashes.entry(tick).or_default().insert(slot, hash);
                self.check_hashes(tick);
            }
            LEAVE => {
                let why = r.str8().unwrap_or_default();
                self.remove_peer(from, if why.is_empty() { "left" } else { &why });
            }
            ALIVE => {
                let now = self.clock.unwrap_or_else(Instant::now);
                let Role::Host(h) = &mut self.role else { return };
                let Some(&slot) = h.by_peer.get(&from) else { return };
                if self.state == State::Running && h.active.contains(&slot) {
                    h.heard.insert(slot, now);
                }
            }
            RESTORED => {
                let Some(tick) = r.u32() else { return };
                let Role::Host(h) = &mut self.role else { return };
                let Some(&slot) = h.by_peer.get(&from) else { return };
                if let Some(rs) = &mut h.restore {
                    if rs.tick == tick && rs.sent {
                        rs.loaded.insert(slot);
                    }
                }
            }
            CUSTOM => {
                let (Some(_), Some(data)) = (r.u8(), r.bytes32(1 << 20)) else { return };
                let Role::Host(h) = &self.role else { return };
                let Some(&slot) = h.by_peer.get(&from) else { return };
                let now = self.clock.unwrap_or_else(Instant::now);
                let Role::Host(h) = &mut self.role else { return };
                let budget = h.custom_budget.entry(slot).or_insert_with(|| crate::limit::Bucket::new(CUSTOM_RATE, CUSTOM_BURST, now));
                if !budget.take(data.len().max(CUSTOM_MIN_COST) as f64, now) {
                    self.kick(slot, "sent too much");
                    return;
                }
                let data = data.to_vec();
                self.relay_custom(slot, data);
            }
            _ => {}
        }
    }

    fn slot_of(&self, peer: PeerId) -> Option<Slot> {
        match &self.role {
            Role::Host(h) => h.by_peer.get(&peer).copied(),
            Role::Client(_) => None,
        }
    }

    fn on_hello(&mut self, from: PeerId, r: &mut Rd) {
        let magic_ok = r.take(4) == Some(&MAGIC[..]);
        let version = r.u16();
        let (Some(name), Some(password), Some(build)) = (r.str8(), r.str8(), r.str8()) else { return };
        let reject = |s: &mut Session, why: &str| s.send(from, msg_reason(REJECT, why));
        if !magic_ok || version != Some(VERSION) {
            return reject(self, "different m2native version");
        }
        let Role::Host(h) = &self.role else { return };
        if let Some(&slot) = h.by_peer.get(&from) {
            // Asked again (a retry): same answer.
            return self.welcome(from, slot);
        }
        if self.state != State::Lobby {
            return reject(self, "the game has already started");
        }
        if build != self.cfg.build {
            return reject(self, "different game version");
        }
        if password != self.cfg.password {
            return reject(self, "wrong password");
        }
        let Some(slot) = (1..self.cfg.max_players).find(|s| !self.roster.contains_key(s)) else {
            return reject(self, "the game is full");
        };
        let name = if name.is_empty() { "Player".to_string() } else { name };
        self.roster.insert(slot, Player { slot, peer: from, name });
        if let Role::Host(h) = &mut self.role {
            h.by_peer.insert(from, slot);
        }
        self.welcome(from, slot);
        self.send_roster();
        self.events.push(SessionEvent::RosterChanged);
    }

    fn welcome(&mut self, to: PeerId, slot: Slot) {
        let mut v = vec![WELCOME, slot];
        v.extend_from_slice(&(self.cfg.tick.as_millis().min(u16::MAX as u128) as u16).to_be_bytes());
        v.extend_from_slice(&(self.cfg.input_delay.min(u16::MAX as u32) as u16).to_be_bytes());
        v.push(self.cfg.max_players);
        self.send(to, v);
    }

    fn send_roster(&mut self) {
        let mut v = vec![ROSTER];
        put_roster(&mut v, &self.roster);
        self.broadcast(&v);
    }

    fn remove_peer(&mut self, peer: PeerId, why: &str) {
        let Role::Host(h) = &mut self.role else { return };
        let Some(slot) = h.by_peer.remove(&peer) else { return };
        match self.state {
            State::Running => {
                if h.active.contains(&slot) && !h.leaving.iter().any(|(s, _)| *s == slot) {
                    h.leaving.push((slot, why.to_string()));
                }
            }
            _ => {
                if let Some(p) = self.roster.remove(&slot) {
                    self.events.push(SessionEvent::PlayerLeft { slot, name: p.name, reason: why.to_string() });
                }
                self.send_roster();
                self.events.push(SessionEvent::RosterChanged);
            }
        }
    }

    /// Host: send a player away (in the game, it leaves at the next sealed tick).
    pub fn kick(&mut self, slot: Slot, why: &str) {
        let Some(p) = self.roster.get(&slot).map(|p| p.peer) else { return };
        if !self.is_host() || slot == 0 {
            return;
        }
        self.send(p, msg_reason(LEAVE, why));
        self.remove_peer(p, why);
    }

    /// Host: start the game with everyone in the lobby. `settings` (map, options)
    /// and `seed` reach every player with the start.
    pub fn start(&mut self, seed: u64, settings: Vec<u8>, now: Instant) {
        if !self.is_host() || self.state != State::Lobby {
            return;
        }
        self.state = State::Running;
        self.seed = seed;
        let mut v = vec![START];
        v.extend_from_slice(&seed.to_be_bytes());
        v.extend_from_slice(&(self.cfg.tick.as_millis().min(u16::MAX as u128) as u16).to_be_bytes());
        v.extend_from_slice(&(self.cfg.input_delay.min(u16::MAX as u32) as u16).to_be_bytes());
        v.extend_from_slice(&(settings.len() as u32).to_be_bytes());
        v.extend_from_slice(&settings);
        put_roster(&mut v, &self.roster);
        self.broadcast(&v);
        self.settings = settings.clone();
        let slots: BTreeSet<Slot> = self.roster.keys().copied().collect();
        if let Role::Host(h) = &mut self.role {
            h.t0 = Some(now);
            h.heard = slots.iter().map(|s| (*s, now)).collect();
            h.input_at = h.heard.clone();
            h.active = slots;
        }
        self.events.push(SessionEvent::Started { seed, settings });
    }

    /// Host: seal every tick that is due and complete, or overdue by
    /// [`SessionConfig::seal_slack`].
    fn seal(&mut self, now: Instant) {
        if self.state != State::Running {
            return;
        }
        let tick = self.cfg.tick;
        let delay = self.cfg.input_delay;
        let stall = self.cfg.stall_timeout;
        let slack = self.cfg.seal_slack;
        if !self.resume_after_restore(now) {
            return;
        }
        // Players not heard from for too long are out (from the next sealed tick).
        if let Role::Host(h) = &self.role {
            let silent: Vec<PeerId> = h
                .by_peer
                .iter()
                .filter(|(_, s)| h.active.contains(s) && h.heard.get(s).is_some_and(|t| now.saturating_duration_since(*t) >= stall))
                .map(|(p, _)| *p)
                .collect();
            for p in silent {
                self.send(p, msg_reason(LEAVE, "dropped: no input for too long"));
                self.remove_peer(p, "timed out");
            }
        }
        loop {
            let Role::Host(h) = &mut self.role else { return };
            let t = h.next_seal;
            let Some(t0) = h.t0 else { return };
            let due = t0 + tick * t;
            if now < due {
                return;
            }
            if t >= delay {
                if !h.got.contains(&(t, 0)) {
                    // Our own input is missing: the application stopped taking
                    // frames (a hitch). The host waits for itself.
                    return;
                }
                let leaving: BTreeSet<Slot> = h.leaving.iter().map(|(s, _)| *s).collect();
                let missing = h.active.iter().any(|s| !leaving.contains(s) && !h.got.contains(&(t, *s)));
                if missing && now < due + slack {
                    return;
                }
                // Past the deadline the tick is sealed without the late input;
                // it runs at a later tick when it comes.
            }
            // After a stall of our own, carry on at normal pace instead of racing
            // to catch up.
            if now > due + tick * delay + slack {
                if let Some(t0) = now.checked_sub(tick * t) {
                    h.t0 = Some(t0);
                }
            }
            let left = std::mem::take(&mut h.leaving);
            for (s, _) in &left {
                h.active.remove(s);
            }
            let mut inputs = Vec::new();
            for &s in &h.active {
                if let Some(cmds) = h.inputs.remove(&(t, s)) {
                    if !cmds.is_empty() {
                        inputs.push((s, cmds));
                    }
                }
            }
            // Inputs for this tick from players who left are dropped with it.
            h.inputs.retain(|(tt, _), _| *tt > t);
            h.got.retain(|(tt, _)| *tt > t);
            h.next_seal = t + 1;
            let frame = Frame { tick: t, inputs, left };
            for (s, _) in &frame.left {
                self.roster.remove(s);
            }
            let msg = encode_frame(&frame);
            self.broadcast(&msg);
            self.frames.push_back(frame);
        }
    }

    /// Host: hold the game for a sync restore. No more ticks are sealed; the
    /// players are told (SYNCWAIT). Returns the last sealed tick, the one to
    /// run to before [`Session::send_restore`] (None: nothing sealed yet, or
    /// not a running host).
    pub fn hold_for_restore(&mut self) -> Option<u32> {
        if self.state != State::Running {
            return None;
        }
        let Role::Host(h) = &mut self.role else { return None };
        let tick = h.next_seal.checked_sub(1)?;
        if h.restore.is_none() {
            h.restore = Some(HostRestore { tick, sent: false, loaded: BTreeSet::new() });
            let mut v = vec![SYNCWAIT];
            v.extend_from_slice(&tick.to_be_bytes());
            self.broadcast(&v);
        }
        Some(tick)
    }

    /// Host: the tick a held game waits at, if one is held.
    pub fn restore_tick(&self) -> Option<u32> {
        match &self.role {
            Role::Host(h) => h.restore.as_ref().map(|r| r.tick),
            Role::Client(c) => c.restore.as_ref().map(|r| r.0),
        }
    }

    /// Host: send the state after the held tick to every player. The host's own
    /// copy counts as loaded.
    pub fn send_restore(&mut self, state: &[u8]) {
        let Role::Host(h) = &mut self.role else { return };
        let Some(rs) = &mut h.restore else { return };
        if rs.sent {
            return;
        }
        rs.sent = true;
        rs.loaded.insert(0);
        let tick = rs.tick;
        h.client_hashes.clear();
        h.desynced.clear();
        self.own_hashes.clear();
        let total = state.len() as u32;
        let mut off = 0usize;
        loop {
            let end = (off + RESTORE_PART).min(state.len());
            let mut v = vec![RESTORE];
            v.extend_from_slice(&tick.to_be_bytes());
            v.extend_from_slice(&total.to_be_bytes());
            v.extend_from_slice(&(off as u32).to_be_bytes());
            v.extend_from_slice(&((end - off) as u32).to_be_bytes());
            v.extend_from_slice(&state[off..end]);
            self.broadcast(&v);
            off = end;
            if off >= state.len() {
                break;
            }
        }
    }

    /// Host: whether ticks may be sealed (no restore held, or every player has
    /// loaded the restored state, in which case sealing starts again from the
    /// tick after it, at normal pace).
    fn resume_after_restore(&mut self, now: Instant) -> bool {
        let delay = self.cfg.input_delay;
        let period = self.cfg.tick;
        let Role::Host(h) = &mut self.role else { return true };
        let Some(rs) = &h.restore else { return true };
        let leaving: BTreeSet<Slot> = h.leaving.iter().map(|(s, _)| *s).collect();
        if !rs.sent || h.active.iter().any(|s| !leaving.contains(s) && !rs.loaded.contains(s)) {
            return false;
        }
        let tick = rs.tick;
        h.restore = None;
        h.next_seal = tick + 1;
        h.inputs.retain(|(t, _), _| *t > tick);
        h.got.retain(|(t, _)| *t > tick);
        // Inputs for the ticks right after the restore that never came (the
        // frames that would have sent them were dropped) count as empty; if
        // they do come, their commands run all the same.
        for t in tick + 1..=tick + delay {
            for &s in &h.active {
                h.got.insert((t, s));
            }
        }
        // Nobody sent input while the game was held.
        for s in h.active.clone() {
            h.heard.insert(s, now);
            h.input_at.insert(s, now);
        }
        h.t0 = now.checked_sub(period * (tick + 1));
        self.events.push(SessionEvent::Resumed { tick });
        true
    }

    fn check_hashes(&mut self, tick: u32) {
        let Some(&own) = self.own_hashes.get(&tick) else { return };
        let Role::Host(h) = &mut self.role else { return };
        let Some(theirs) = h.client_hashes.get(&tick) else { return };
        let bad: Vec<Slot> = theirs.iter().filter(|(_, h)| **h != own).map(|(s, _)| *s).collect();
        if bad.is_empty() || !h.desynced.insert(tick) {
            return;
        }
        // Each tick is reported once, with the players found to differ so far.
        let mut v = vec![DESYNC];
        v.extend_from_slice(&tick.to_be_bytes());
        v.push(bad.len() as u8);
        v.extend_from_slice(&bad);
        self.broadcast(&v);
        self.events.push(SessionEvent::Desync { tick, slots: bad });
    }

    fn relay_custom(&mut self, from: Slot, data: Vec<u8>) {
        let mut v = vec![CUSTOM, from];
        v.extend_from_slice(&(data.len() as u32).to_be_bytes());
        v.extend_from_slice(&data);
        let skip = self.roster.get(&from).map(|p| p.peer);
        for p in self.client_peers() {
            if Some(p) != skip {
                self.send(p, v.clone());
            }
        }
        if from != 0 {
            self.events.push(SessionEvent::Custom { from, data });
        }
    }

    // ------------------------------------------------------------ client

    fn client_message(&mut self, from: PeerId, msg: &[u8]) {
        let Role::Client(c) = &self.role else { return };
        if from != c.host {
            return;
        }
        let mut r = Rd(&msg[1..]);
        match msg[0] {
            WELCOME => {
                let (Some(slot), Some(tick_ms), Some(delay), Some(max)) = (r.u8(), r.u16(), r.u16(), r.u8()) else { return };
                if self.state == State::Joining {
                    self.my_slot = Some(slot);
                    self.cfg.tick = Duration::from_millis(tick_ms as u64);
                    self.cfg.input_delay = delay as u32;
                    self.cfg.max_players = max;
                    self.state = State::Lobby;
                    self.events.push(SessionEvent::Joined { slot });
                }
            }
            REJECT => {
                let why = r.str8().unwrap_or_default();
                self.events.push(SessionEvent::Rejected(why.clone()));
                self.end(&why);
            }
            ROSTER => {
                if let Some(roster) = read_roster(&mut r) {
                    self.roster = roster;
                    self.events.push(SessionEvent::RosterChanged);
                }
            }
            START => {
                let (Some(seed), Some(tick_ms), Some(delay)) = (r.u64(), r.u16(), r.u16()) else { return };
                let Some(settings) = r.bytes32(crate::reliable::MAX_MESSAGE) else { return };
                let settings = settings.to_vec();
                let Some(roster) = read_roster(&mut r) else { return };
                if self.state != State::Lobby {
                    return;
                }
                self.cfg.tick = Duration::from_millis(tick_ms as u64);
                self.cfg.input_delay = delay as u32;
                self.roster = roster;
                self.seed = seed;
                self.settings = settings.clone();
                self.state = State::Running;
                self.events.push(SessionEvent::Started { seed, settings });
            }
            FRAME => {
                let Some(f) = decode_frame(msg) else { return };
                let Role::Client(c) = &mut self.role else { return };
                if self.state != State::Running || f.tick != c.next_expected {
                    return;
                }
                c.next_expected += 1;
                for (s, _) in &f.left {
                    self.roster.remove(s);
                }
                if f.left.iter().any(|(s, _)| Some(*s) == self.my_slot) {
                    let why = f.left.iter().find(|(s, _)| Some(*s) == self.my_slot).map(|(_, w)| w.clone()).unwrap_or_default();
                    self.frames.push_back(f);
                    self.end(&format!("removed from the game: {why}"));
                    return;
                }
                self.frames.push_back(f);
            }
            HASH => {
                let (Some(tick), Some(hash)) = (r.u32(), r.u64()) else { return };
                if let Role::Client(c) = &mut self.role {
                    c.host_hashes.insert(tick, hash);
                }
                self.client_check(tick);
            }
            DESYNC => {
                let (Some(tick), Some(n)) = (r.u32(), r.u8()) else { return };
                let Some(slots) = r.take(n as usize) else { return };
                let slots = slots.to_vec();
                if let Role::Client(c) = &mut self.role {
                    if c.desynced.insert(tick) {
                        self.events.push(SessionEvent::Desync { tick, slots });
                    }
                }
            }
            LEAVE => {
                let why = r.str8().unwrap_or_default();
                self.end(if why.is_empty() { "the host ended the game" } else { &why });
            }
            CUSTOM => {
                let (Some(from), Some(data)) = (r.u8(), r.bytes32(1 << 20)) else { return };
                self.events.push(SessionEvent::Custom { from, data: data.to_vec() });
            }
            SYNCWAIT => {
                let Some(tick) = r.u32() else { return };
                if self.state == State::Running {
                    self.events.push(SessionEvent::SyncWait { tick });
                }
            }
            RESTORE => {
                let (Some(tick), Some(total), Some(off)) = (r.u32(), r.u32(), r.u32()) else { return };
                let Some(part) = r.bytes32(crate::reliable::MAX_MESSAGE) else { return };
                let (total, off) = (total as usize, off as usize);
                if self.state != State::Running || total > 1 << 30 {
                    return;
                }
                let Role::Client(c) = &mut self.role else { return };
                if off == 0 {
                    c.restore = Some((tick, total, Vec::with_capacity(total)));
                }
                let Some((t, n, buf)) = &mut c.restore else { return };
                if *t != tick || buf.len() != off || off + part.len() > *n {
                    c.restore = None;
                    return;
                }
                buf.extend_from_slice(part);
                if buf.len() < *n {
                    return;
                }
                let Some((tick, _, state)) = c.restore.take() else { return };
                // The state replaces every tick up to `tick`: frames not yet run
                // are dropped, and the next frame is the one after it.
                self.frames.retain(|f| f.tick > tick);
                c.next_expected = c.next_expected.max(tick + 1);
                c.host_hashes.clear();
                c.desynced.clear();
                self.own_hashes.clear();
                self.events.push(SessionEvent::Restore { tick, state });
            }
            _ => {}
        }
    }

    /// Client: the restored state after `tick` is loaded.
    pub fn restored(&mut self, tick: u32) {
        if let Role::Client(c) = &self.role {
            let host = c.host;
            let mut v = vec![RESTORED];
            v.extend_from_slice(&tick.to_be_bytes());
            self.send(host, v);
        }
    }

    fn client_check(&mut self, tick: u32) {
        let Some(&own) = self.own_hashes.get(&tick) else { return };
        let me = self.my_slot.unwrap_or(0);
        let Role::Client(c) = &mut self.role else { return };
        let Some(&host) = c.host_hashes.get(&tick) else { return };
        if host != own && c.desynced.insert(tick) {
            self.events.push(SessionEvent::Desync { tick, slots: vec![me] });
        }
    }

    // ------------------------------------------------------------ the application side

    /// Give a command (any bytes, at most [`MAX_COMMAND`]); it runs `input_delay`
    /// ticks after the tick that is taken next.
    pub fn submit(&mut self, command: Vec<u8>) {
        if command.len() <= MAX_COMMAND && self.pending.len() < MAX_COMMANDS_PER_TICK && self.state == State::Running {
            self.pending.push(command);
        }
    }

    /// The next sealed tick to run, if there is one. Taking a frame also sends our
    /// commands given since the previous one, for tick `frame.tick + input_delay`.
    pub fn next_frame(&mut self) -> Option<Frame> {
        let f = self.frames.pop_front()?;
        if self.state == State::Running {
            let target = f.tick + self.cfg.input_delay;
            let cmds = std::mem::take(&mut self.pending);
            match &mut self.role {
                Role::Host(h) => h.place(0, target, cmds),
                Role::Client(c) => {
                    let host = c.host;
                    c.last_sent = self.clock;
                    let mut v = vec![INPUT];
                    v.extend_from_slice(&target.to_be_bytes());
                    put_cmds(&mut v, &cmds);
                    self.send(host, v);
                }
            }
        }
        Some(f)
    }

    /// Frames received or sealed and not taken yet.
    pub fn frames_ready(&self) -> usize {
        self.frames.len()
    }

    /// Host: players lagging behind: no INPUT from them for longer than a
    /// command may take (`input_delay` ticks plus [`SessionConfig::seal_slack`]).
    /// The game does not wait for them; they are dropped after
    /// [`SessionConfig::stall_timeout`].
    pub fn waiting_for(&self) -> Vec<Slot> {
        match (&self.role, self.clock) {
            (Role::Host(h), Some(now)) if self.state == State::Running => {
                let late = self.cfg.tick * self.cfg.input_delay + self.cfg.seal_slack;
                let leaving: BTreeSet<Slot> = h.leaving.iter().map(|(s, _)| *s).collect();
                h.active
                    .iter()
                    .copied()
                    .filter(|s| *s != 0 && !leaving.contains(s) && h.input_at.get(s).is_some_and(|t| now.saturating_duration_since(*t) >= late))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Host: the latest tick every other player still in the game has taken
    /// to run, from the ticks of their inputs (None while one has sent none;
    /// `u32::MAX` with nobody else). A host about to end the game waits for
    /// this to reach the last tick, so players behind it run to the end too.
    pub fn players_taken(&self) -> Option<u32> {
        let Role::Host(h) = &self.role else { return None };
        let leaving: BTreeSet<Slot> = h.leaving.iter().map(|(s, _)| *s).collect();
        let mut low = u32::MAX;
        for s in h.active.iter().filter(|s| **s != 0 && !leaving.contains(s)) {
            low = low.min(h.last_input.get(s)?.saturating_sub(self.cfg.input_delay));
        }
        Some(low)
    }

    /// Report our state hash after running `tick`.
    pub fn report_hash(&mut self, tick: u32, hash: u64) {
        self.own_hashes.insert(tick, hash);
        if let Some(&newest) = self.own_hashes.keys().next_back() {
            let keep = newest.saturating_sub(HASH_HISTORY);
            self.own_hashes.retain(|t, _| *t >= keep);
            match &mut self.role {
                Role::Host(h) => {
                    h.client_hashes.retain(|t, _| *t >= keep);
                    h.desynced.retain(|t| *t >= keep);
                }
                Role::Client(c) => {
                    c.host_hashes.retain(|t, _| *t >= keep);
                    c.desynced.retain(|t| *t >= keep);
                }
            }
        }
        match &self.role {
            Role::Host(_) => {
                self.broadcast(&msg_hash(tick, hash));
                self.check_hashes(tick);
            }
            Role::Client(c) => {
                let host = c.host;
                self.send(host, msg_hash(tick, hash));
                self.client_check(tick);
            }
        }
    }

    /// Lobby chat or settings, to every player (relayed by the host).
    pub fn send_custom(&mut self, data: &[u8]) {
        if matches!(self.state, State::Ended(_) | State::Joining) {
            return;
        }
        match &self.role {
            Role::Host(_) => self.relay_custom(0, data.to_vec()),
            Role::Client(c) => {
                let host = c.host;
                let mut v = vec![CUSTOM, self.my_slot.unwrap_or(0)];
                v.extend_from_slice(&(data.len() as u32).to_be_bytes());
                v.extend_from_slice(data);
                self.send(host, v);
            }
        }
    }

    /// Leave the game (a host ends it for everyone).
    pub fn leave(&mut self, link: &mut dyn Link) {
        match &self.role {
            Role::Host(_) => self.broadcast(&msg_reason(LEAVE, "the host ended the game")),
            Role::Client(c) => {
                let host = c.host;
                self.send(host, msg_reason(LEAVE, "left"));
            }
        }
        self.flush(link);
        self.end("left");
    }

    /// Timers (sealing ticks on the host) and sending.
    pub fn poll(&mut self, now: Instant, link: &mut dyn Link) {
        self.clock = Some(now);
        if self.is_host() {
            self.seal(now);
        } else if self.state == State::Running {
            if let Role::Client(c) = &mut self.role {
                if c.last_sent.is_none_or(|t| now.saturating_duration_since(t) >= ALIVE_EVERY) {
                    c.last_sent = Some(now);
                    let host = c.host;
                    self.send(host, vec![ALIVE]);
                }
            }
        }
        self.flush(link);
    }

    fn flush(&mut self, link: &mut dyn Link) {
        for (to, msg) in std::mem::take(&mut self.outbox) {
            link.send_session(to, &msg);
        }
    }

    /// Poll an endpoint and route its events: session messages and link changes go
    /// to the session, everything else is returned for the application.
    pub fn pump(&mut self, ep: &mut Endpoint, now: Instant) -> Vec<NetEvent> {
        if let Role::Client(c) = &self.role {
            if !c.hello_sent && ep.is_connected(c.host) {
                let host = c.host;
                self.on_connected(host);
            }
        }
        let mut rest = Vec::new();
        for ev in ep.poll(now) {
            match ev {
                NetEvent::Message { from, channel: SESSION, data } => self.on_message(from, &data),
                NetEvent::PeerConnected { peer, .. } => {
                    self.on_connected(peer);
                    rest.push(ev);
                }
                NetEvent::PeerDisconnected { peer, .. } => {
                    self.on_disconnected(peer);
                    rest.push(ev);
                }
                other => rest.push(other),
            }
        }
        self.poll(now, ep);
        rest
    }
}

/// What a deterministic simulation offers to run in a session.
pub trait Simulation {
    /// Run one sealed tick: remove the players in `frame.left`, apply the commands in
    /// `frame.inputs` (in that order), then step the simulation.
    fn run_tick(&mut self, frame: &Frame);
    /// A hash of the whole simulation state (see [`crate::hash::StateHasher`]).
    fn state_hash(&self) -> u64;
}

/// Run every frame that is ready; report the state hash after ticks that are
/// multiples of `hash_every` (0: never). Returns how many ticks ran.
pub fn run_ready<S: Simulation + ?Sized>(session: &mut Session, sim: &mut S, hash_every: u32) -> u32 {
    run_ready_max(session, sim, hash_every, u32::MAX)
}

/// [`run_ready`], at most `max` ticks: a player that is behind catches up a
/// bounded number of ticks a call (its screen and input go on meanwhile); the
/// rest wait in [`Session::frames_ready`].
pub fn run_ready_max<S: Simulation + ?Sized>(session: &mut Session, sim: &mut S, hash_every: u32, max: u32) -> u32 {
    let mut n = 0;
    while n < max {
        let Some(f) = session.next_frame() else { break };
        sim.run_tick(&f);
        if hash_every != 0 && f.tick % hash_every == 0 {
            session.report_hash(f.tick, sim.state_hash());
        }
        n += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let f = Frame { tick: 77, inputs: vec![(0, vec![b"move".to_vec(), vec![]]), (3, vec![vec![1; 300]])], left: vec![(2, "timed out".into())] };
        assert_eq!(decode_frame(&encode_frame(&f)), Some(f));
        assert!(decode_frame(&[FRAME, 0, 0]).is_none());
        let empty = Frame { tick: 0, inputs: vec![], left: vec![] };
        assert_eq!(decode_frame(&encode_frame(&empty)), Some(empty));
    }
}
