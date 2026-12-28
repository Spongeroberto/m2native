//! Lockstep sessions over the in-memory network: deterministic, no sockets.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use m2_net::lockstep::{run_ready, run_ready_max, Frame, Link, Slot, State};
use m2_net::mem::MemNet;
use m2_net::{PeerId, Session, SessionConfig, SessionEvent, Simulation, StateHasher};

/// A toy deterministic simulation: folds every command into a running state.
#[derive(Default)]
struct Toy {
    state: u64,
    ticks: u32,
    players: BTreeSet<Slot>,
    /// (tick, slot) of every removal.
    removed: Vec<(u32, Slot)>,
    commands: u64,
    /// Corrupt the state after this tick (desync tests).
    corrupt_at: Option<u32>,
    /// Every command run: (tick, slot, command).
    log: Vec<(u32, Slot, Vec<u8>)>,
    /// The state after each tick.
    hist: Vec<u64>,
}

impl Toy {
    fn new(players: &[Slot]) -> Toy {
        Toy { players: players.iter().copied().collect(), ..Toy::default() }
    }
}

impl Simulation for Toy {
    fn run_tick(&mut self, f: &Frame) {
        assert_eq!(f.tick, self.ticks, "frames run in order, none skipped");
        for (s, _) in &f.left {
            assert!(self.players.remove(s));
            self.removed.push((f.tick, *s));
        }
        for (s, cmds) in &f.inputs {
            assert!(self.players.contains(s), "input from a player who is not in the game");
            for c in cmds {
                self.state = self.state.rotate_left(7) ^ StateHasher::new().u8(*s).bytes(c).finish();
                self.commands += 1;
                self.log.push((f.tick, *s, c.clone()));
            }
        }
        self.state = self.state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        if self.corrupt_at == Some(f.tick) {
            self.state ^= 1;
        }
        self.hist.push(self.state);
        self.ticks += 1;
    }

    fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.state).u32(self.ticks);
        for p in &self.players {
            h.u8(*p);
        }
        h.finish()
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

const HOST: PeerId = PeerId(100);

fn cfg() -> SessionConfig {
    SessionConfig { tick: Duration::from_millis(50), input_delay: 3, max_players: 8, stall_timeout: Duration::from_secs(2), seal_slack: Duration::from_millis(100), build: "b1".into(), password: String::new() }
}

/// Host plus `n` clients, connected and in the lobby.
fn lobby(n: u64, cfg: SessionConfig) -> (MemNet, Vec<Session>, Instant) {
    let mut net = MemNet::new();
    let mut sessions = vec![Session::host(HOST, "Host", cfg.clone())];
    for i in 1..=n {
        sessions.push(Session::join(PeerId(100 + i), &format!("P{i}"), HOST, cfg.clone()));
    }
    for i in 1..=n {
        net.connect(&mut sessions, HOST, PeerId(100 + i));
    }
    let t0 = Instant::now();
    net.run(&mut sessions, t0);
    (net, sessions, t0)
}

fn all_events(sessions: &mut [Session]) -> Vec<Vec<SessionEvent>> {
    sessions.iter_mut().map(|s| s.events()).collect()
}

/// Advance time in 10 ms steps up to `until`; players in `frozen` do not run frames.
#[allow(clippy::too_many_arguments)]
fn play(net: &mut MemNet, sessions: &mut [Session], sims: &mut [Toy], now: &mut Instant, until: Instant, rng: &mut Rng, frozen: &[usize], events: &mut [Vec<SessionEvent>]) {
    while *now < until {
        *now += Duration::from_millis(10);
        net.run(sessions, *now);
        for (i, s) in sessions.iter_mut().enumerate() {
            if frozen.contains(&i) {
                continue;
            }
            if s.state() == &State::Running && rng.next().is_multiple_of(3) {
                let n = rng.next() % 3;
                for _ in 0..n {
                    let len = (rng.next() % 40) as usize;
                    s.submit((0..len).map(|_| rng.next() as u8).collect());
                }
            }
            run_ready(s, &mut sims[i], 10);
        }
        net.run(sessions, *now);
        for (i, s) in sessions.iter_mut().enumerate() {
            events[i].extend(s.events());
        }
    }
}

#[test]
fn players_run_identical_frames() {
    let (mut net, mut sessions, mut now) = lobby(3, cfg());
    let ev = all_events(&mut sessions);
    assert!(ev[1].contains(&SessionEvent::Joined { slot: 1 }));
    assert_eq!(sessions[3].slot(), Some(3));
    assert_eq!(sessions[2].roster().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Host", "P1", "P2", "P3"]);

    sessions[0].start(0xfeed, b"map=mp_01".to_vec(), now);
    net.run(&mut sessions, now);
    for s in &sessions {
        assert_eq!(s.state(), &State::Running);
        assert_eq!((s.seed(), s.settings()), (0xfeed, &b"map=mp_01"[..]));
    }
    let mut sims: Vec<Toy> = (0..4).map(|_| Toy::new(&[0, 1, 2, 3])).collect();
    let mut events = vec![Vec::new(); 4];
    let mut rng = Rng(42);
    let end = now + Duration::from_secs(15);
    play(&mut net, &mut sessions, &mut sims, &mut now, end, &mut rng, &[], &mut events);
    // Let the last frames arrive everywhere.
    net.run(&mut sessions, now);
    for (i, s) in sessions.iter_mut().enumerate() {
        run_ready(s, &mut sims[i], 10);
    }

    let ticks = sims[0].ticks;
    assert!((290..=301).contains(&ticks), "15 s at 50 ms per tick, got {ticks}");
    for (i, sim) in sims.iter().enumerate() {
        assert_eq!(sim.ticks, ticks, "player {i} ran every sealed frame");
        assert_eq!(sim.state, sims[0].state, "player {i} has the same state");
        assert_eq!(sim.commands, sims[0].commands);
    }
    assert!(sims[0].commands > 500, "commands from every player went through ({})", sims[0].commands);
    for e in &events {
        assert!(!e.iter().any(|e| matches!(e, SessionEvent::Desync { .. })), "{e:?}");
    }
}

#[test]
fn a_desync_is_reported_to_everyone() {
    let (mut net, mut sessions, mut now) = lobby(2, cfg());
    sessions[0].start(1, Vec::new(), now);
    let mut sims: Vec<Toy> = (0..3).map(|_| Toy::new(&[0, 1, 2])).collect();
    sims[2].corrupt_at = Some(95);
    let mut events = vec![Vec::new(); 3];
    let end = now + Duration::from_secs(8);
    play(&mut net, &mut sessions, &mut sims, &mut now, end, &mut Rng(7), &[], &mut events);
    // Hashes every 10 ticks: the first one after the corruption is tick 100.
    let want = SessionEvent::Desync { tick: 100, slots: vec![2] };
    assert!(events[0].contains(&want), "host: {:?}", events[0]);
    assert!(events[1].contains(&want), "other player: {:?}", events[1]);
    assert!(events[2].contains(&want), "the player out of step: {:?}", events[2]);
    assert!(!events[0].iter().any(|e| matches!(e, SessionEvent::Desync { tick, .. } if *tick < 100)));
}

#[test]
fn a_player_who_leaves_is_removed_at_the_same_tick_everywhere() {
    let (mut net, mut sessions, mut now) = lobby(2, cfg());
    sessions[0].start(1, Vec::new(), now);
    let mut sims: Vec<Toy> = (0..3).map(|_| Toy::new(&[0, 1, 2])).collect();
    let mut events = vec![Vec::new(); 3];
    let mut rng = Rng(9);
    let mid = now + Duration::from_secs(3);
    play(&mut net, &mut sessions, &mut sims, &mut now, mid, &mut rng, &[], &mut events);
    net.flush_leave(&mut sessions[1]);
    assert_eq!(sessions[1].state(), &State::Ended("left".into()));
    let end = now + Duration::from_secs(3);
    play(&mut net, &mut sessions, &mut sims, &mut now, end, &mut rng, &[1], &mut events);
    net.run(&mut sessions, now);
    run_ready(&mut sessions[2], &mut sims[2], 10);

    assert_eq!(sims[0].removed.len(), 1);
    assert_eq!(sims[0].removed, sims[2].removed, "same tick on every machine");
    assert_eq!(sims[0].removed[0].1, 1);
    assert_eq!(sims[0].state, sims[2].state);
    assert_eq!(sessions[0].roster().len(), 2);
    assert_eq!(sessions[2].roster().iter().map(|p| p.slot).collect::<Vec<_>>(), [0, 2]);
}

#[test]
fn a_player_who_stops_sending_is_dropped_and_the_game_goes_on() {
    let (mut net, mut sessions, mut now) = lobby(2, cfg());
    sessions[0].start(1, Vec::new(), now);
    let mut sims: Vec<Toy> = (0..3).map(|_| Toy::new(&[0, 1, 2])).collect();
    let mut events = vec![Vec::new(); 3];
    let mut rng = Rng(11);
    let mid = now + Duration::from_secs(2);
    play(&mut net, &mut sessions, &mut sims, &mut now, mid, &mut rng, &[], &mut events);
    let before = sims[0].ticks;
    // Player 2's game hangs: it takes no frames and does not even poll its
    // session, so sends nothing (not even ALIVE).
    let hang = now + Duration::from_millis(1500);
    play(&mut net, &mut sessions[..2], &mut sims[..2], &mut now, hang, &mut rng, &[], &mut events[..2]);
    assert!(sims[0].ticks >= before + 20, "the others go on without its input ({} -> {})", sims[0].ticks, before);
    assert_eq!(sims[1].ticks, sims[0].ticks);
    assert!(sessions[0].waiting_for().contains(&2));
    assert!(!sessions[0].waiting_for().contains(&1));
    let end = now + Duration::from_secs(3);
    play(&mut net, &mut sessions[..2], &mut sims[..2], &mut now, end, &mut rng, &[], &mut events[..2]);
    assert!(sims[0].ticks > before + 30, "after the stall timeout the game goes on without it");
    net.run(&mut sessions, now);
    assert_eq!(sims[0].removed.len(), 1);
    assert_eq!(sims[0].removed[0].1, 2);
    assert_eq!(sims[0].removed, sims[1].removed);
    assert_eq!(sims[0].state, sims[1].state);
    // The frozen player learns it was dropped once it looks again.
    assert!(matches!(sessions[2].state(), State::Ended(why) if why.contains("dropped")), "{:?}", sessions[2].state());
}

#[test]
fn the_host_turns_players_away() {
    let mut c = cfg();
    c.password = "secret".into();
    c.max_players = 2;
    let mut net = MemNet::new();
    let ok = SessionConfig { password: "secret".into(), ..cfg() };
    let mut sessions = vec![
        Session::host(HOST, "Host", c),
        Session::join(PeerId(1), "Wrong password", HOST, SessionConfig { password: "nope".into(), ..cfg() }),
        Session::join(PeerId(2), "Other build", HOST, SessionConfig { build: "b2".into(), ..ok.clone() }),
        Session::join(PeerId(3), "First", HOST, ok.clone()),
        Session::join(PeerId(4), "Too many", HOST, ok.clone()),
    ];
    for i in 1..=4 {
        net.connect(&mut sessions, HOST, PeerId(i));
        net.run(&mut sessions, Instant::now());
    }
    let ev = all_events(&mut sessions);
    assert!(ev[1].contains(&SessionEvent::Rejected("wrong password".into())), "{:?}", ev[1]);
    assert!(ev[2].contains(&SessionEvent::Rejected("different game version".into())));
    assert!(ev[3].contains(&SessionEvent::Joined { slot: 1 }));
    assert!(ev[4].contains(&SessionEvent::Rejected("the game is full".into())));
    assert_eq!(sessions[0].roster().len(), 2);

    // After the start nobody joins.
    let now = Instant::now();
    sessions[0].start(5, Vec::new(), now);
    sessions.push(Session::join(PeerId(5), "Late", HOST, ok));
    net.connect(&mut sessions, HOST, PeerId(5));
    net.run(&mut sessions, now);
    assert!(sessions[5].events().contains(&SessionEvent::Rejected("the game has already started".into())));
}

#[test]
fn lobby_chat_kick_and_disconnect() {
    let (mut net, mut sessions, now) = lobby(3, cfg());
    all_events(&mut sessions);
    sessions[1].send_custom(b"hello from 1");
    sessions[0].send_custom(b"hello from host");
    net.run(&mut sessions, now);
    let ev = all_events(&mut sessions);
    assert!(ev[0].contains(&SessionEvent::Custom { from: 1, data: b"hello from 1".to_vec() }));
    assert!(ev[2].contains(&SessionEvent::Custom { from: 1, data: b"hello from 1".to_vec() }));
    assert!(ev[3].contains(&SessionEvent::Custom { from: 0, data: b"hello from host".to_vec() }));
    assert!(!ev[1].iter().any(|e| matches!(e, SessionEvent::Custom { from: 1, .. })), "not echoed to the sender");

    sessions[0].kick(2, "kicked");
    net.run(&mut sessions, now);
    assert_eq!(sessions[2].state(), &State::Ended("kicked".into()));
    net.disconnect(&mut sessions, HOST, PeerId(103));
    net.run(&mut sessions, now);
    let ev = all_events(&mut sessions);
    assert!(ev[0].iter().any(|e| matches!(e, SessionEvent::PlayerLeft { slot: 3, reason, .. } if reason == "connection lost")));
    assert_eq!(sessions[1].roster().iter().map(|p| p.slot).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(sessions[3].state(), &State::Ended("the host left".into()));
}

#[test]
fn the_host_removes_players_who_send_too_much() {
    let (mut net, mut sessions, mut now) = lobby(3, cfg());
    all_events(&mut sessions);
    // Player 1 floods the lobby chat: past its budget it is removed.
    for _ in 0..100 {
        sessions[1].send_custom(&[7; 60_000]);
    }
    sessions[2].send_custom(b"just chatting");
    net.run(&mut sessions, now);
    assert_eq!(sessions[1].state(), &State::Ended("sent too much".into()));
    let ev = all_events(&mut sessions);
    assert!(ev[3].contains(&SessionEvent::Custom { from: 2, data: b"just chatting".to_vec() }));
    let relayed = ev[3].iter().filter(|e| matches!(e, SessionEvent::Custom { from: 1, .. })).count();
    assert!(relayed < 100, "not everything was relayed ({relayed})");
    assert_eq!(sessions[0].roster().iter().map(|p| p.slot).collect::<Vec<_>>(), [0, 2, 3]);

    // In the game, a player who sends more than MAX_INPUT_BYTES of commands for
    // one tick leaves at the same tick on every machine.
    sessions[0].start(3, Vec::new(), now);
    let mut sims: Vec<Toy> = (0..4).map(|_| Toy::new(&[0, 2, 3])).collect();
    let mut events = vec![Vec::new(); 4];
    let mut rng = Rng(5);
    let mid = now + Duration::from_secs(1);
    play(&mut net, &mut sessions, &mut sims, &mut now, mid, &mut rng, &[1], &mut events);
    let mut big = vec![0x06];
    big.extend_from_slice(&(sims[0].ticks + 4).to_be_bytes());
    big.extend_from_slice(&2u16.to_be_bytes());
    for _ in 0..2 {
        big.extend_from_slice(&40_000u16.to_be_bytes());
        big.extend_from_slice(&[1; 40_000]);
    }
    assert!(big.len() > m2_net::lockstep::MAX_INPUT_BYTES);
    sessions[0].on_message(PeerId(103), &big);
    let end = now + Duration::from_secs(1);
    play(&mut net, &mut sessions, &mut sims, &mut now, end, &mut rng, &[1], &mut events);
    assert_eq!(sims[0].removed.len(), 1);
    assert_eq!(sims[0].removed[0].1, 3);
    assert_eq!(sims[0].removed, sims[2].removed, "same tick on every machine");
    assert_eq!(sims[0].state, sims[2].state);
    assert!(sims[0].ticks > 30);
}

#[test]
fn when_the_host_leaves_the_game_ends() {
    let (mut net, mut sessions, now) = lobby(2, cfg());
    sessions[0].start(1, Vec::new(), now);
    net.run(&mut sessions, now);
    net.flush_leave(&mut sessions[0]);
    net.run(&mut sessions, now);
    for s in &sessions[1..] {
        assert_eq!(s.state(), &State::Ended("the host ended the game".into()));
    }
}

#[test]
fn a_slow_start_does_not_race_to_catch_up() {
    let (mut net, mut sessions, now) = lobby(1, cfg());
    sessions[0].start(1, Vec::new(), now);
    // Nobody polls for 2 s (a loading screen), then normal play.
    let later = now + Duration::from_secs(2);
    net.run(&mut sessions, later);
    let mut sims: Vec<Toy> = (0..2).map(|_| Toy::new(&[0, 1])).collect();
    for (i, s) in sessions.iter_mut().enumerate() {
        run_ready(s, &mut sims[i], 0);
    }
    // Only the first ticks (no input needed yet) could be sealed in the burst.
    assert!(sims[0].ticks <= 4, "{}", sims[0].ticks);
}

fn toy_bytes(t: &Toy) -> Vec<u8> {
    let mut v = t.state.to_be_bytes().to_vec();
    v.extend_from_slice(&t.ticks.to_be_bytes());
    v.extend(t.players.iter().copied());
    v
}

fn toy_load(t: &mut Toy, b: &[u8]) {
    t.state = u64::from_be_bytes(b[0..8].try_into().unwrap());
    t.ticks = u32::from_be_bytes(b[8..12].try_into().unwrap());
    t.players = b[12..].iter().copied().collect();
    t.corrupt_at = None;
}

/// The sync restore (GameStateConfirmSyncRestore): after a desync the host holds
/// the game, sends its state, every player loads it and the game goes on in step.
#[test]
fn a_desync_is_mended_by_restoring_the_hosts_state() {
    let (mut net, mut sessions, mut now) = lobby(2, cfg());
    sessions[0].start(3, Vec::new(), now);
    let mut sims: Vec<Toy> = (0..3).map(|_| Toy::new(&[0, 1, 2])).collect();
    sims[2].corrupt_at = Some(95);
    let mut rng = Rng(11);
    let mut held: Option<u32> = None;
    let mut sent = false;
    let mut waits = [false; 3];
    let mut restores = [0u32; 3];
    let mut resumed = None;
    let end = now + Duration::from_secs(20);
    while now < end {
        now += Duration::from_millis(10);
        net.run(&mut sessions, now);
        for (i, s) in sessions.iter_mut().enumerate() {
            if s.state() == &State::Running && rng.next().is_multiple_of(3) {
                s.submit(vec![rng.next() as u8; 5]);
            }
            for e in s.events() {
                match e {
                    SessionEvent::Desync { .. } if i == 0 && held.is_none() => held = s.hold_for_restore(),
                    SessionEvent::SyncWait { .. } => waits[i] = true,
                    SessionEvent::Restore { tick, state } => {
                        toy_load(&mut sims[i], &state);
                        assert_eq!(sims[i].ticks, tick + 1);
                        restores[i] += 1;
                        s.restored(tick);
                    }
                    SessionEvent::Resumed { tick } => resumed = Some(tick),
                    _ => {}
                }
            }
            if let (0, Some(t), false) = (i, held, sent) {
                // Run to the held tick, then send the state.
                run_ready(s, &mut sims[0], 10);
                if sims[0].ticks == t + 1 {
                    s.send_restore(&toy_bytes(&sims[0]));
                    sent = true;
                }
                continue;
            }
            run_ready(s, &mut sims[i], 10);
        }
    }
    net.run(&mut sessions, now);
    for (i, s) in sessions.iter_mut().enumerate() {
        run_ready(s, &mut sims[i], 10);
    }
    let t = held.expect("the host held the game");
    assert!(t >= 100, "held after the desync at 100: {t}");
    assert_eq!(resumed, Some(t), "the game went on after the restore");
    assert_eq!(&waits[1..], &[true, true], "the players were told to wait");
    assert_eq!(&restores[1..], &[1, 1]);
    assert!(sims[0].ticks > t + 100, "ticks after the restore: {}", sims[0].ticks);
    for (i, sim) in sims.iter().enumerate() {
        assert_eq!((sim.ticks, sim.state), (sims[0].ticks, sims[0].state), "player {i} is back in step");
    }
    for s in &sessions {
        assert_eq!(s.state(), &State::Running);
    }
}

// ---------------------------------------------------------------- late inputs

/// A network with a one-way latency per (from, to); each pair's messages arrive
/// in order once due.
struct LagNet {
    queue: Vec<(Instant, PeerId, PeerId, Vec<u8>)>,
    latency: HashMap<(PeerId, PeerId), Duration>,
    last: HashMap<(PeerId, PeerId), Instant>,
    now: Instant,
}

struct LagLink<'a> {
    net: &'a mut LagNet,
    me: PeerId,
}

impl Link for LagLink<'_> {
    fn send_session(&mut self, to: PeerId, msg: &[u8]) -> bool {
        let key = (self.me, to);
        let d = self.net.latency.get(&key).copied().unwrap_or_default();
        let at = (self.net.now + d).max(self.net.last.get(&key).copied().unwrap_or(self.net.now));
        self.net.last.insert(key, at);
        self.net.queue.push((at, to, self.me, msg.to_vec()));
        true
    }
}

impl LagNet {
    fn new(now: Instant) -> LagNet {
        LagNet { queue: Vec::new(), latency: HashMap::new(), last: HashMap::new(), now }
    }

    /// Both ways between `a` and `b`.
    fn lag(&mut self, a: PeerId, b: PeerId, d: Duration) {
        self.latency.insert((a, b), d);
        self.latency.insert((b, a), d);
    }

    fn run(&mut self, sessions: &mut [Session], now: Instant) {
        self.now = now;
        for _ in 0..4 {
            for s in sessions.iter_mut() {
                let me = s.local_id();
                s.poll(now, &mut LagLink { net: self, me });
            }
            let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.queue).into_iter().partition(|m| m.0 <= now);
            self.queue = rest;
            for (_, to, from, msg) in due {
                if let Some(s) = sessions.iter_mut().find(|s| s.local_id() == to) {
                    s.on_message(from, &msg);
                }
            }
        }
    }
}

/// Host plus `n` clients over a [`LagNet`] (no latency yet), in the lobby.
fn lag_lobby(n: u64, cfg: SessionConfig) -> (LagNet, Vec<Session>, Instant) {
    let now = Instant::now();
    let mut net = LagNet::new(now);
    let mut sessions = vec![Session::host(HOST, "Host", cfg.clone())];
    for i in 1..=n {
        let mut s = Session::join(PeerId(100 + i), &format!("P{i}"), HOST, cfg.clone());
        s.on_connected(HOST);
        sessions.push(s);
    }
    net.run(&mut sessions, now);
    (net, sessions, now)
}

/// A command that names its player, a counter, and the tick it is meant for.
fn cmd(slot: Slot, n: u32, meant: u32) -> Vec<u8> {
    let mut v = vec![slot];
    v.extend_from_slice(&n.to_be_bytes());
    v.extend_from_slice(&meant.to_be_bytes());
    v
}

fn meant_tick(c: &[u8]) -> u32 {
    u32::from_be_bytes(c[5..9].try_into().unwrap())
}

/// The ticks every simulation has run, and that their states agree over them.
fn same_history(sims: &[Toy]) -> usize {
    let n = sims.iter().map(|s| s.hist.len()).min().unwrap();
    for (i, s) in sims.iter().enumerate() {
        assert_eq!(s.hist[..n], sims[0].hist[..n], "player {i}'s state differs");
        let log: Vec<_> = s.log.iter().filter(|e| (e.0 as usize) < n).collect();
        let host: Vec<_> = sims[0].log.iter().filter(|e| (e.0 as usize) < n).collect();
        assert_eq!(log, host, "player {i} ran other commands");
    }
    n
}

/// One player's input comes later than the seal deadline every time: the host
/// seals on time without it, its commands run at a later tick, the same one on
/// every machine, and none is lost.
#[test]
fn a_player_with_late_input_does_not_hold_up_the_others() {
    let cfg = SessionConfig { stall_timeout: Duration::from_secs(5), ..cfg() };
    let delay = cfg.input_delay;
    let (mut net, mut sessions, mut now) = lag_lobby(2, cfg);
    // 300 ms each way to player 2: its input is ~600 ms late, the deadline 250.
    net.lag(HOST, PeerId(102), Duration::from_millis(300));
    sessions[0].start(7, Vec::new(), now);
    let start = now;
    let mut sims: Vec<Toy> = (0..3).map(|_| Toy::new(&[0, 1, 2])).collect();
    let mut rng = Rng(3);
    let mut given: Vec<Vec<Vec<u8>>> = vec![Vec::new(); 3];
    let quiet = now + Duration::from_secs(10);
    let end = now + Duration::from_secs(13);
    while now < end {
        now += Duration::from_millis(10);
        net.run(&mut sessions, now);
        for (i, s) in sessions.iter_mut().enumerate() {
            if now < quiet && s.state() == &State::Running && rng.next().is_multiple_of(4) {
                let c = cmd(i as Slot, given[i].len() as u32, sims[i].ticks + delay);
                given[i].push(c.clone());
                s.submit(c);
            }
            run_ready(s, &mut sims[i], 10);
        }
        net.run(&mut sessions, now);
    }
    let elapsed = (now - start).as_millis() as u32 / 50;
    assert!(sims[0].ticks + 5 >= elapsed, "the host kept time: {} ticks in {elapsed}", sims[0].ticks);
    assert!(sims[1].ticks + 2 >= sims[0].ticks, "player 1 is not held up: {} vs {}", sims[1].ticks, sims[0].ticks);
    assert!(sims[2].ticks + 12 >= sims[0].ticks, "player 2 is only its latency behind: {} vs {}", sims[2].ticks, sims[0].ticks);
    assert!(same_history(&sims) as u32 + 12 >= sims[0].ticks);
    for (i, sim) in sims.iter().enumerate() {
        for slot in 0..3u8 {
            let ran: Vec<&Vec<u8>> = sim.log.iter().filter(|e| e.1 == slot).map(|e| &e.2).collect();
            let want: Vec<&Vec<u8>> = given[slot as usize].iter().collect();
            assert_eq!(ran, want, "player {i} ran every command of slot {slot} once, in order");
        }
    }
    assert!(given[2].len() > 20);
    // On time: the host's and player 1's commands run at the tick they were meant for;
    // player 2's later.
    for e in &sims[0].log {
        let meant = meant_tick(&e.2);
        if e.1 == 2 {
            assert!(e.0 > meant, "a late command runs later: {} vs {meant}", e.0);
        } else {
            assert_eq!(e.0, meant, "slot {} on time", e.1);
        }
    }
    for s in &sessions {
        assert_eq!(s.state(), &State::Running);
    }
}

/// A player that stops running frames for a while (a hitch shorter than the
/// stall timeout) does not stop the others, and catches up afterwards, a
/// bounded number of ticks a step.
#[test]
fn a_lagging_player_catches_up() {
    let cfg = SessionConfig { stall_timeout: Duration::from_secs(5), ..cfg() };
    let (mut net, mut sessions, mut now) = lag_lobby(2, cfg);
    sessions[0].start(8, Vec::new(), now);
    let mut sims: Vec<Toy> = (0..3).map(|_| Toy::new(&[0, 1, 2])).collect();
    let mut rng = Rng(5);
    let mut tick_all = |net: &mut LagNet, sessions: &mut [Session], sims: &mut [Toy], now: &mut Instant, frozen: bool, max: u32| -> u32 {
        *now += Duration::from_millis(10);
        net.run(sessions, *now);
        let mut ran = 0;
        for (i, s) in sessions.iter_mut().enumerate() {
            if i == 2 && frozen {
                continue;
            }
            if s.state() == &State::Running && rng.next().is_multiple_of(4) {
                s.submit(vec![i as u8, rng.next() as u8]);
            }
            let n = run_ready_max(s, &mut sims[i], 10, if i == 2 { max } else { u32::MAX });
            if i == 2 {
                ran = n;
            }
        }
        net.run(sessions, *now);
        ran
    };
    for _ in 0..100 {
        tick_all(&mut net, &mut sessions, &mut sims, &mut now, false, u32::MAX);
    }
    let before = sims[0].ticks;
    // Player 2 hangs for 3 s.
    for _ in 0..300 {
        tick_all(&mut net, &mut sessions, &mut sims, &mut now, true, 0);
    }
    assert!(sims[0].ticks >= before + 55, "the game went on: {} -> {}", before, sims[0].ticks);
    assert_eq!(sims[1].ticks, sims[0].ticks);
    assert!(sessions[0].waiting_for().contains(&2), "the host sees it lag");
    assert!(sessions[0].players_taken().unwrap() + 50 < sims[0].ticks, "and how far behind it is");
    let behind = sessions[2].frames_ready();
    assert!(behind >= 55, "player 2 has the frames waiting: {behind}");
    // It runs at most 8 ticks a 10 ms step (20 come in a second): back at the head in well under a second.
    let mut steps = 0;
    while sessions[2].frames_ready() > 1 || sims[2].ticks + 1 < sims[0].ticks {
        let n = tick_all(&mut net, &mut sessions, &mut sims, &mut now, false, 8);
        assert!(n <= 8);
        steps += 1;
        assert!(steps < 100, "caught up within a second ({} behind)", sessions[2].frames_ready());
    }
    for _ in 0..100 {
        tick_all(&mut net, &mut sessions, &mut sims, &mut now, false, 8);
    }
    assert!(sims[2].ticks + 1 >= sims[0].ticks);
    assert!(same_history(&sims) as u32 + 1 >= sims[0].ticks);
    assert!(sims[2].log.iter().filter(|e| e.1 == 2).count() > 10, "its commands went through");
    assert!(!sessions[0].waiting_for().contains(&2));
    assert!(sessions[0].players_taken().unwrap() + 2 >= sims[0].ticks);
    for s in &sessions {
        assert_eq!(s.state(), &State::Running);
    }
}

fn raw_input(tick: u32, cmds: &[Vec<u8>]) -> Vec<u8> {
    let mut v = vec![0x06];
    v.extend_from_slice(&tick.to_be_bytes());
    v.extend_from_slice(&(cmds.len() as u16).to_be_bytes());
    for c in cmds {
        v.extend_from_slice(&(c.len() as u16).to_be_bytes());
        v.extend_from_slice(c);
    }
    v
}

/// Inputs for ticks long sealed are not dropped: they go into the first tick
/// not sealed, in the order given, into the next one when a tick is full; a
/// replayed input is ignored.
#[test]
fn a_late_command_is_never_dropped() {
    let cfg = SessionConfig { stall_timeout: Duration::from_secs(10), ..cfg() };
    let (mut net, mut sessions, mut now) = lag_lobby(1, cfg);
    sessions[0].start(9, Vec::new(), now);
    let mut sims: Vec<Toy> = (0..2).map(|_| Toy::new(&[0, 1])).collect();
    // Player 1 runs nothing (sends no input of its own); the host goes on.
    for _ in 0..100 {
        now += Duration::from_millis(10);
        net.run(&mut sessions, now);
        run_ready(&mut sessions[0], &mut sims[0], 10);
    }
    let sealed = sims[0].ticks;
    assert!(sealed >= 15, "{sealed}");
    let a = b"late a".to_vec();
    let b = vec![b'b'; 40_000];
    let c = vec![b'c'; 40_000];
    let from = PeerId(101);
    sessions[0].on_message(from, &raw_input(5, std::slice::from_ref(&a)));
    sessions[0].on_message(from, &raw_input(6, std::slice::from_ref(&b)));
    sessions[0].on_message(from, &raw_input(7, std::slice::from_ref(&c)));
    // Replayed: not run twice.
    sessions[0].on_message(from, &raw_input(6, &[b"again".to_vec()]));
    for _ in 0..30 {
        now += Duration::from_millis(10);
        net.run(&mut sessions, now);
        run_ready(&mut sessions[0], &mut sims[0], 10);
    }
    let mine: Vec<(u32, &[u8])> = sims[0].log.iter().filter(|e| e.1 == 1).map(|e| (e.0, &e.2[..])).collect();
    assert_eq!(mine.len(), 3, "each late command ran once");
    assert_eq!((mine[0].1, mine[1].1, mine[2].1), (&a[..], &b[..], &c[..]), "in the order given");
    assert!(mine[0].0 >= sealed, "at a tick not sealed when it came");
    assert_eq!(mine[1].0, mine[0].0, "with room, the same tick");
    assert_eq!(mine[2].0, mine[0].0 + 1, "past MAX_INPUT_BYTES, the next");
    // Player 1 catches up on every frame and ran the same.
    while run_ready_max(&mut sessions[1], &mut sims[1], 10, 50) > 0 {}
    assert_eq!(sims[1].log, sims[0].log);
    assert_eq!(sims[1].hist, sims[0].hist);
}

/// A player busy for longer than the stall timeout (saving, a long load) but
/// still polling its session is not dropped: it sends ALIVE. It then catches up.
#[test]
fn a_busy_player_that_still_polls_is_not_dropped() {
    let (mut net, mut sessions, mut now) = lobby(2, cfg());
    sessions[0].start(1, Vec::new(), now);
    let mut sims: Vec<Toy> = (0..3).map(|_| Toy::new(&[0, 1, 2])).collect();
    let mut events = vec![Vec::new(); 3];
    let mut rng = Rng(13);
    let mid = now + Duration::from_secs(1);
    play(&mut net, &mut sessions, &mut sims, &mut now, mid, &mut rng, &[], &mut events);
    // 4 s without taking a frame (the stall timeout is 2 s); polled all along.
    let busy = now + Duration::from_secs(4);
    play(&mut net, &mut sessions, &mut sims, &mut now, busy, &mut rng, &[2], &mut events);
    assert!(sims[0].removed.is_empty(), "not dropped: {:?}", sims[0].removed);
    assert_eq!(sessions[2].state(), &State::Running);
    assert!(sessions[2].frames_ready() >= 70);
    let end = now + Duration::from_secs(1);
    play(&mut net, &mut sessions, &mut sims, &mut now, end, &mut rng, &[], &mut events);
    assert!(sims[2].ticks + 1 >= sims[0].ticks, "caught up: {} vs {}", sims[2].ticks, sims[0].ticks);
    assert!(same_history(&sims) as u32 + 1 >= sims[0].ticks);
}
