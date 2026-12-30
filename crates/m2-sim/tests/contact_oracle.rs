//! A `record_rigid.js` run with the solver hooks (`M2_ORACLE_RIGID` = its
//! rigid.jsonl): every solve 0x10078fd0 the game ran, put through
//! `contact::solve` from the recorded entry state, must leave the recorded
//! velocities and spins bit for bit. Does nothing without the variable.
use m2_sim::contact::{solve, Contact};
use m2_sim::rigid::Body;
use std::collections::HashMap;

fn u(v: &serde_json::Value) -> u32 {
    v.as_u64().unwrap() as u32
}
fn f(v: &serde_json::Value) -> f32 {
    f32::from_bits(u(v))
}
fn fa<const N: usize>(v: &serde_json::Value, o: usize) -> [f32; N] {
    std::array::from_fn(|i| f(&v[o + i]))
}

#[test]
fn oracle_solves_match_the_game() {
    let Ok(path) = std::env::var("M2_ORACLE_RIGID") else { return };
    let text = std::fs::read_to_string(path).expect("recording");
    let lines: Vec<serde_json::Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let (mut n, mut exact) = (0, 0);
    for (i, r) in lines.iter().enumerate() {
        if r["ev"] != "solve" {
            continue;
        }
        let Some(out) = lines[i + 1..].iter().find(|x| x["ev"] == "solved") else { break };
        let keys: Vec<String> = r["bs"].as_object().unwrap().keys().cloned().collect();
        let index: HashMap<String, usize> = keys.iter().enumerate().map(|(i, k)| (k.clone(), i)).collect();
        let mut bodies: Vec<Body> = keys
            .iter()
            .map(|k| {
                let b = &r["bs"][k];
                let ii = &b["ii"];
                let mut body = Body {
                    gravity: fa(&b["g"], 0),
                    pos: fa(&b["p"], 0),
                    quat: fa(&b["q"], 0),
                    vel: fa(&b["v"], 0),
                    ang: fa(&b["w"], 0),
                    mass: f(&b["m"]),
                    ..Default::default()
                };
                body.iw_inv = [fa(ii, 0), fa(ii, 4), fa(ii, 8)];
                body
            })
            .collect();
        let ptr = |v: &serde_json::Value| -> Option<usize> {
            let p = u(v);
            (p != 0).then(|| index[&format!("0x{p:x}")])
        };
        let mut cs: Vec<Contact> = r["cs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| Contact::new(&mut bodies, [ptr(&c[0]), ptr(&c[1])], fa(c, 4), fa(c, 8), f(&c[7]), f(&c[2]), f(&c[3])))
            .collect();
        let a = &r["a"];
        solve(&mut cs, &mut bodies, f(&a[0]), f(&a[1]), f(&a[2]));
        n += 1;
        let ok = keys.iter().enumerate().all(|(i, k)| {
            let o = &out["bs"][k];
            bodies[i].vel == fa::<3>(&o["v"], 0) && bodies[i].ang == fa::<3>(&o["w"], 0)
        });
        if ok {
            exact += 1;
        } else if n - exact <= 3 {
            // The first record word that differs, for the listing.
            for (j, c) in cs.iter().enumerate() {
                let want = &out["cs"][j];
                if let Some(w) = (0..0x69).find(|&w| c.w[w].to_bits() != u(&want[w]) && ![0x30, 0x31, 0x67, 0x68].contains(&w)) {
                    eprintln!("t {} contact {j}: word +{:#x} port {} game {}", r["t"], w * 4, c.w[w], f(&want[w]));
                    break;
                }
            }
        }
    }
    eprintln!("solves {n} exact {exact}");
    assert!(n > 0);
    assert_eq!(exact, n);
}
