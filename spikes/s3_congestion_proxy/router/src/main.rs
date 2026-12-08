// THROWAWAY spike router. Not product code. Grid A* + PathFinder negotiation, 2 layers.
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Deserialize, Clone)]
struct Pad { x0: f64, y0: f64, x1: f64, y1: f64, th: bool, f: bool, b: bool }
#[derive(Deserialize)]
struct Board { outline: [f64; 4], nets: Vec<Vec<Pad>>, obstacles: Vec<Pad> }

#[derive(Serialize)]
struct Out {
    iters: usize, converged: bool, unrouted_nets: usize, overflow_final: usize,
    overflow_iter0: usize, unrouted_iter0: usize, wirelen_mm: f64, vias: usize, ms: u128,
    bw: usize, bh: usize, bin_mm: f64, demand0: Vec<u32>, demand_final: Vec<u32>, cap: Vec<u32>,
}

const PITCH: f64 = 0.4;      // track 0.2 + clearance 0.2
const INFL: f64 = 0.3;       // clearance + half track
const BIN_MM: f64 = 4.0;
const VIA_COST: f32 = 5.0;

struct Grid { w: usize, h: usize, ox: f64, oy: f64, owner: Vec<i32> }
impl Grid {
    fn wh(&self) -> usize { self.w * self.h }
    fn cells_in(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(usize, usize)> {
        let i0 = (((x0 - self.ox) / PITCH).ceil().max(0.0)) as usize;
        let j0 = (((y0 - self.oy) / PITCH).ceil().max(0.0)) as usize;
        let i1 = ((((x1 - self.ox) / PITCH).floor()) as i64).min(self.w as i64 - 1);
        let j1 = ((((y1 - self.oy) / PITCH).floor()) as i64).min(self.h as i64 - 1);
        let mut v = vec![];
        if i1 < 0 || j1 < 0 { return v; }
        for j in j0..=(j1 as usize) { for i in i0..=(i1 as usize) { v.push((i, j)); } }
        v
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("json path");
    let max_iter: usize = std::env::args().nth(2).map(|s| s.parse().unwrap()).unwrap_or(10);
    let bd: Board = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let t0 = std::time::Instant::now();
    let [lx, ly, rx, ry] = bd.outline;
    let w = ((rx - lx) / PITCH).ceil() as usize + 1;
    let h = ((ry - ly) / PITCH).ceil() as usize + 1;
    let wh = w * h;
    let mut g = Grid { w, h, ox: lx, oy: ly, owner: vec![-1; 2 * wh] };
    // outline margin
    for j in 0..h { for i in 0..w {
        let x = lx + i as f64 * PITCH; let y = ly + j as f64 * PITCH;
        if x < lx + 0.5 || x > rx - 0.5 || y < ly + 0.5 || y > ry - 0.5 { g.owner[j * w + i] = -2; g.owner[wh + j * w + i] = -2; }
    } }
    let layers = |p: &Pad| -> Vec<usize> { let mut v = vec![]; if p.f || p.th { v.push(0); } if p.b || p.th { v.push(1); } v };
    for p in &bd.obstacles { for l in layers(p) { for (i, j) in g.cells_in(p.x0 - INFL, p.y0 - INFL, p.x1 + INFL, p.y1 + INFL) { g.owner[l * wh + j * w + i] = -2; } } }
    for (k, net) in bd.nets.iter().enumerate() { for p in net { for l in layers(p) {
        for (i, j) in g.cells_in(p.x0 - INFL, p.y0 - INFL, p.x1 + INFL, p.y1 + INFL) {
            let o = &mut g.owner[l * wh + j * w + i];
            if *o == -1 { *o = k as i32; } else if *o != k as i32 { *o = -2; }
        } } } }
    // terminals
    let mut terms: Vec<Vec<Vec<usize>>> = vec![]; // net -> pad -> node ids
    for (k, net) in bd.nets.iter().enumerate() {
        let mut tp = vec![];
        for p in net {
            let mut cells = g.cells_in(p.x0, p.y0, p.x1, p.y1);
            if cells.is_empty() {
                let cx = ((p.x0 + p.x1) / 2.0 - lx) / PITCH; let cy = ((p.y0 + p.y1) / 2.0 - ly) / PITCH;
                cells.push((cx.round().clamp(0.0, w as f64 - 1.0) as usize, cy.round().clamp(0.0, h as f64 - 1.0) as usize));
            }
            let mut ids = vec![];
            for l in layers(p) { for &(i, j) in &cells { let n = l * wh + j * w + i; g.owner[n] = k as i32; ids.push(n); } }
            tp.push(ids);
        }
        terms.push(tp);
    }
    let n_nodes = 2 * wh;
    let mut usage = vec![0u16; n_nodes];
    let mut hist = vec![0f32; n_nodes];
    let mut stamp = vec![0u32; n_nodes];
    let mut gcost = vec![0f32; n_nodes];
    let mut parent = vec![u32::MAX; n_nodes];
    let mut mine = vec![u32::MAX; n_nodes]; // net-tag of ownership by the net being routed
    let mut cur_stamp = 0u32;
    let mut routes: Vec<Vec<usize>> = vec![vec![]; bd.nets.len()];
    let mut failed = vec![false; bd.nets.len()];
    let mut vias_of = vec![0usize; bd.nets.len()];
    // net order: small bbox first
    let mut order: Vec<usize> = (0..bd.nets.len()).collect();
    let bbox = |net: &Vec<Pad>| { let (mut a, mut b, mut c, mut d) = (1e9f64, 1e9f64, -1e9f64, -1e9f64); for p in net { a = a.min(p.x0); b = b.min(p.y0); c = c.max(p.x1); d = d.max(p.y1); } (c - a) + (d - b) };
    order.sort_by(|&a, &b| bbox(&bd.nets[a]).partial_cmp(&bbox(&bd.nets[b])).unwrap());
    let center = |n: usize| -> (f64, f64) { let c = n % wh; ((c % w) as f64, (c / w) as f64) };
    let mut pres = 0.5f32;
    let mut res_iter0 = (0usize, 0usize, vec![0u32; 0]);
    let mut iters_done = 0;
    let mut overflow = 0usize;
    let (bw, bh) = (((rx - lx) / BIN_MM).ceil() as usize + 1, ((ry - ly) / BIN_MM).ceil() as usize + 1);
    let bin_of = |n: usize| -> usize { let c = n % wh; let (i, j) = (c % w, c / w); (j as f64 * PITCH / BIN_MM) as usize * bw + (i as f64 * PITCH / BIN_MM) as usize };
    let demand_map = |usage: &Vec<u16>| { let mut m = vec![0u32; bw * bh]; for n in 0..n_nodes { if usage[n] > 0 { m[bin_of(n)] += usage[n] as u32; } } m };
    let mut cap = vec![0u32; bw * bh];
    for n in 0..n_nodes { if g.owner[n] == -1 { cap[bin_of(n)] += 1; } }

    for it in 0..max_iter {
        iters_done = it + 1;
        for &k in &order {
            if it > 0 && !failed[k] && !routes[k].iter().any(|&n| usage[n] > 1) { continue; } // only reroute congested/failed
            for &n in &routes[k] { usage[n] -= 1; }
            routes[k].clear(); failed[k] = false; vias_of[k] = 0;
            let tp = &terms[k];
            let tag = k as u32;
            let mut tree: Vec<usize> = tp[0].clone();
            for &n in &tree { if mine[n] != tag { mine[n] = tag; } }
            let mut remaining: Vec<usize> = (1..tp.len()).collect();
            let mut path_nodes: Vec<usize> = tp[0].clone();
            let mut ok = true;
            while !remaining.is_empty() {
                // nearest unconnected pad to tree (by manhattan of first terminal vs tree cells sample)
                let mut best = 0; let mut bd_ = f64::MAX;
                for (ri, &pi) in remaining.iter().enumerate() {
                    let (cx, cy) = center(tp[pi][0]);
                    for &t in tree.iter().step_by(((tree.len() / 50) + 1).max(1)) { let (tx, ty) = center(t); let d = (cx - tx).abs() + (cy - ty).abs(); if d < bd_ { bd_ = d; best = ri; } }
                }
                let pi = remaining.swap_remove(best);
                let target: &Vec<usize> = &tp[pi];
                let (mut tx0, mut ty0, mut tx1, mut ty1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
                for &t in target { let (x, y) = center(t); tx0 = tx0.min(x); ty0 = ty0.min(y); tx1 = tx1.max(x); ty1 = ty1.max(y); }
                cur_stamp += 1;
                let mut heap: BinaryHeap<Reverse<(u32, u32)>> = BinaryHeap::new(); // (f*1000, node)
                let hfun = |n: usize| -> f32 { let (x, y) = center(n); (((tx0 - x).max(0.0).max(x - tx1)) + ((ty0 - y).max(0.0).max(y - ty1))) as f32 };
                for &s in &tree { stamp[s] = cur_stamp; gcost[s] = 0.0; parent[s] = u32::MAX; heap.push(Reverse((((hfun(s)) * 1000.0) as u32, s as u32))); }
                let tset: std::collections::HashSet<usize> = target.iter().cloned().collect();
                let mut found: Option<usize> = None;
                let mut expansions = 0usize;
                while let Some(Reverse((_, nn))) = heap.pop() {
                    let n = nn as usize;
                    if tset.contains(&n) { found = Some(n); break; }
                    expansions += 1; if expansions > 3_000_000 { break; }
                    let gn = gcost[n];
                    let l = n / wh; let c = n % wh; let (i, j) = (c % w, c / w);
                    let mut nb: [usize; 5] = [usize::MAX; 5];
                    if i > 0 { nb[0] = l * wh + c - 1; } if i + 1 < w { nb[1] = l * wh + c + 1; }
                    if j > 0 { nb[2] = l * wh + c - w; } if j + 1 < h { nb[3] = l * wh + c + w; }
                    nb[4] = (1 - l) * wh + c;
                    for (ni, &m) in nb.iter().enumerate() {
                        if m == usize::MAX { continue; }
                        let o = g.owner[m];
                        if o == -2 || (o >= 0 && o != k as i32) { continue; }
                        let mut step = if mine[m] == tag { 0.0 } else { 1.0 + hist[m] + pres * usage[m] as f32 };
                        if ni == 4 { step += VIA_COST; }
                        let ng = gn + step;
                        if stamp[m] != cur_stamp || ng < gcost[m] {
                            stamp[m] = cur_stamp; gcost[m] = ng; parent[m] = n as u32;
                            heap.push(Reverse((((ng + hfun(m)) * 1000.0) as u32, m as u32)));
                        }
                    }
                }
                match found {
                    None => { ok = false; break; }
                    Some(mut n) => {
                        loop {
                            if mine[n] != tag { mine[n] = tag; path_nodes.push(n); tree.push(n); }
                            let p = parent[n]; if p == u32::MAX { break; }
                            if (p as usize) / wh != n / wh { vias_of[k] += 1; }
                            n = p as usize;
                        }
                        for &t in target { if mine[t] != tag { mine[t] = tag; path_nodes.push(t); tree.push(t); } }
                    }
                }
            }
            // commit usage (pad cells included; they are unique per net so never conflict)
            path_nodes.sort_unstable(); path_nodes.dedup();
            for &n in &path_nodes { usage[n] += 1; }
            routes[k] = path_nodes;
            failed[k] = !ok;
            for &n in &routes[k] { mine[n] = u32::MAX; }
        }
        overflow = usage.iter().filter(|&&u| u > 1).count();
        let unrouted = failed.iter().filter(|&&f| f).count();
        if it == 0 { res_iter0 = (overflow, unrouted, demand_map(&usage)); }
        if overflow == 0 && unrouted == 0 { break; }
        for n in 0..n_nodes { if usage[n] > 1 { hist[n] += 0.5 * (usage[n] - 1) as f32; } }
        pres *= 1.6;
    }
    let unrouted = failed.iter().filter(|&&f| f).count();
    let wl: usize = routes.iter().map(|r| r.len()).sum();
    let out = Out { iters: iters_done, converged: overflow == 0 && unrouted == 0, unrouted_nets: unrouted, overflow_final: overflow,
        overflow_iter0: res_iter0.0, unrouted_iter0: res_iter0.1, wirelen_mm: wl as f64 * PITCH, vias: vias_of.iter().sum(), ms: t0.elapsed().as_millis(),
        bw, bh, bin_mm: BIN_MM, demand0: res_iter0.2, demand_final: demand_map(&usage), cap };
    println!("{}", serde_json::to_string(&out).unwrap());
}
