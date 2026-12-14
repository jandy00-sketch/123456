//! 악몽침식 경로 계산기
//!
//! 격자 지도에서 시작방 → (모든 방을 한 번씩) → 보스방 으로 가는 경로 중,
//! "오염되기 전에 들어가는 방" 이 가장 많은 경로를 찾는다.
//!
//! 핵심 아이디어
//! - 각 방이 오염되는 턴 = 가장 가까운 오염원까지의 칸 수(+지연값).
//! - 플레이어는 0턴에 시작방에 있고, 한 번 움직일 때마다 1턴이 지난다.
//! - 도착 턴 t < 오염 턴 c 이면 "깨끗한 상태로 도착".
//! - 모든 방이 오염되는 시점 이후의 이동은 점수에 영향이 없으므로,
//!   앞부분(접두 경로)만 전부 따져 보고, 점수가 높은 앞부분부터
//!   "나머지 방을 전부 돌고 보스방에서 끝낼 수 있는지" 를 확인한다.
//! - 오염원 위치가 무작위면 수천 번 배치를 뽑아 "방 v가 t턴에 깨끗할 확률" 을
//!   구하고, 그 확률의 합(= 기대 깨끗한 방 수)이 가장 큰 경로를 같은 방식으로 찾는다.

use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use std::fs;
use std::process;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const NEVER: u32 = u32::MAX;

// ───────────────────────────── 설정 / 입력 ─────────────────────────────

struct Options {
    map_path: String,
    random_k: Option<usize>,
    samples: usize,
    seed: Option<u64>,
    diag: bool,
    delay: u32,
    b_up: bool,
    depth_cap: usize,
}

struct MapDef {
    w: usize,
    h: usize,
    start: Option<(usize, usize)>,
    boss: Option<(usize, usize)>,
    sources: Vec<(usize, usize)>,
    blocked: Vec<(usize, usize)>,
    random_k: Option<usize>,
}

fn die(msg: &str) -> ! {
    eprintln!("오류: {msg}");
    process::exit(1);
}

fn print_help() {
    println!(
        "악몽침식 경로 계산기

사용법:
  cargo run --release -- <지도파일> [옵션]

옵션:
  --random K     오염원 위치를 모를 때: 오염원 K개를 무작위로 배치해 시뮬레이션
                 (지도 파일에 '오염원개수 K' 를 적어도 같습니다)
  --samples N    무작위 시뮬레이션 횟수 (기본 3000)
  --seed S       무작위 씨앗값. 같은 값을 주면 매번 같은 결과가 나옵니다
  --diag         오염이 대각선 방향으로도 퍼진다고 가정 (기본: 상하좌우만)
  --delay D      오염 도착을 D턴 늦춰서 계산 (기본 0)
                 예) --delay 1 : 오염이 퍼지는 그 턴에 들어가도 깨끗한 것으로 인정
  --b-up         B 값이 커질수록 '위쪽' 으로 표시 (기본: B가 커지면 '아래')
  --depth N      앞부분 탐색 최대 길이 (기본 16). 지도가 아주 크면 줄이세요
  -h, --help     이 도움말

예:
  cargo run --release -- maps/example.txt
  cargo run --release -- maps/random_example.txt --samples 5000 --seed 42"
    );
}

fn parse_args() -> Options {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print_help();
        process::exit(0);
    }
    let mut o = Options {
        map_path: String::new(),
        random_k: None,
        samples: 3000,
        seed: None,
        diag: false,
        delay: 0,
        b_up: false,
        depth_cap: 16,
    };
    let mut i = 0;
    let num = |i: usize, name: &str| -> u64 {
        args.get(i + 1)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or_else(|| die(&format!("{name} 뒤에는 숫자가 와야 합니다")))
    };
    while i < args.len() {
        match args[i].as_str() {
            "--random" => {
                o.random_k = Some(num(i, "--random") as usize);
                i += 1;
            }
            "--samples" => {
                o.samples = (num(i, "--samples") as usize).max(1);
                i += 1;
            }
            "--seed" => {
                o.seed = Some(num(i, "--seed"));
                i += 1;
            }
            "--delay" => {
                o.delay = num(i, "--delay") as u32;
                i += 1;
            }
            "--depth" => {
                o.depth_cap = (num(i, "--depth") as usize).max(1);
                i += 1;
            }
            "--diag" => o.diag = true,
            "--b-up" => o.b_up = true,
            s if s.starts_with("--") => die(&format!("알 수 없는 옵션: {s} (--help 참고)")),
            s => {
                if !o.map_path.is_empty() {
                    die("지도 파일은 하나만 줄 수 있습니다");
                }
                o.map_path = s.to_string();
            }
        }
        i += 1;
    }
    if o.map_path.is_empty() {
        die("지도 파일 경로를 주세요 (--help 참고)");
    }
    o
}

fn parse_map(text: &str) -> MapDef {
    let mut m = MapDef {
        w: 0,
        h: 0,
        start: None,
        boss: None,
        sources: vec![],
        blocked: vec![],
        random_k: None,
    };
    for (ln, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("");
        let cleaned: String = line
            .chars()
            .map(|c| if matches!(c, '(' | ')' | ',' | ':' | '=') { ' ' } else { c })
            .collect();
        let toks: Vec<&str> = cleaned.split_whitespace().collect();
        if toks.is_empty() {
            continue;
        }
        let key = toks[0].to_lowercase();
        let nums: Vec<usize> = toks[1..]
            .iter()
            .map(|t| {
                t.parse::<usize>().unwrap_or_else(|_| {
                    die(&format!("{}번째 줄: '{t}' 는 0 이상의 숫자가 아닙니다", ln + 1))
                })
            })
            .collect();
        let need = |n: usize| {
            if nums.len() != n {
                die(&format!("{}번째 줄: 숫자가 {n}개 필요합니다: {raw}", ln + 1));
            }
        };
        let pairs = || -> Vec<(usize, usize)> {
            if nums.is_empty() || nums.len() % 2 != 0 {
                die(&format!("{}번째 줄: 좌표는 (A,B) 쌍으로 적어야 합니다: {raw}", ln + 1));
            }
            nums.chunks(2).map(|c| (c[0], c[1])).collect()
        };
        match key.as_str() {
            "크기" | "size" => {
                need(2);
                m.w = nums[0];
                m.h = nums[1];
            }
            "시작" | "시작방" | "start" => {
                need(2);
                m.start = Some((nums[0], nums[1]));
            }
            "보스" | "보스방" | "boss" => {
                need(2);
                m.boss = Some((nums[0], nums[1]));
            }
            "오염원" | "source" | "sources" => m.sources.extend(pairs()),
            "막힘" | "벽" | "blocked" | "wall" => m.blocked.extend(pairs()),
            "오염원개수" | "오염원수" | "random" => {
                need(1);
                m.random_k = Some(nums[0]);
            }
            _ => die(&format!("{}번째 줄: 알 수 없는 항목 '{}'", ln + 1, toks[0])),
        }
    }
    if m.w == 0 || m.h == 0 {
        die("지도 파일에 '크기 가로 세로' 가 필요합니다");
    }
    m
}

// ───────────────────────────── 격자 ─────────────────────────────

struct Grid {
    w: usize,
    h: usize,
    cells: usize,
    n_open: usize,
    open: Vec<bool>,
    nbr: Vec<Vec<usize>>,        // 이동 가능한 이웃 (상하좌우)
    spread_nbr: Vec<Vec<usize>>, // 오염이 퍼지는 이웃
    color: Vec<u8>,              // 체스판 색 (짝/홀)
    start: usize,
    boss: usize,
}

impl Grid {
    fn idx(&self, a: usize, b: usize) -> usize {
        b * self.w + a
    }
    fn ab(&self, v: usize) -> (usize, usize) {
        (v % self.w, v / self.w)
    }

    fn build(m: &MapDef, diag: bool) -> Grid {
        let (w, h) = (m.w, m.h);
        let cells = w * h;
        let inside = |p: (usize, usize), what: &str| {
            if p.0 >= w || p.1 >= h {
                die(&format!(
                    "{what} ({},{}) 가 지도 밖입니다 (A는 0~{}, B는 0~{})",
                    p.0,
                    p.1,
                    w - 1,
                    h - 1
                ));
            }
        };
        let mut open = vec![true; cells];
        for &p in &m.blocked {
            inside(p, "막힌 칸");
            open[p.1 * w + p.0] = false;
        }
        let start = m.start.unwrap_or_else(|| die("지도 파일에 '시작 A B' 가 필요합니다"));
        let boss = m.boss.unwrap_or_else(|| die("지도 파일에 '보스 A B' 가 필요합니다"));
        inside(start, "시작방");
        inside(boss, "보스방");
        for &p in &m.sources {
            inside(p, "오염원");
            if !open[p.1 * w + p.0] {
                die(&format!("오염원 ({},{}) 이 막힌 칸 위에 있습니다", p.0, p.1));
            }
        }
        let s = start.1 * w + start.0;
        let bo = boss.1 * w + boss.0;
        if !open[s] || !open[bo] {
            die("시작방/보스방이 막힌 칸으로 지정되어 있습니다");
        }
        let mut nbr = vec![vec![]; cells];
        let mut spread_nbr = vec![vec![]; cells];
        let mut color = vec![0u8; cells];
        for b in 0..h {
            for a in 0..w {
                let v = b * w + a;
                color[v] = ((a + b) % 2) as u8;
                if !open[v] {
                    continue;
                }
                for (da, db) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                    let (na, nb) = (a as i64 + da, b as i64 + db);
                    if na < 0 || nb < 0 || na >= w as i64 || nb >= h as i64 {
                        continue;
                    }
                    let u = nb as usize * w + na as usize;
                    if !open[u] {
                        continue;
                    }
                    let is_diag = da != 0 && db != 0;
                    if !is_diag {
                        nbr[v].push(u);
                    }
                    if !is_diag || diag {
                        spread_nbr[v].push(u);
                    }
                }
            }
        }
        let n_open = open.iter().filter(|&&x| x).count();
        Grid { w, h, cells, n_open, open, nbr, spread_nbr, color, start: s, boss: bo }
    }

    /// 각 방이 오염되는 턴. 도달 불가하면 NEVER.
    fn contam_times(&self, sources: &[usize], delay: u32) -> Vec<u32> {
        let mut dist = vec![NEVER; self.cells];
        let mut q = std::collections::VecDeque::new();
        for &s in sources {
            if dist[s] != 0 {
                dist[s] = 0;
                q.push_back(s);
            }
        }
        while let Some(v) = q.pop_front() {
            for &u in &self.spread_nbr[v] {
                if dist[u] == NEVER {
                    dist[u] = dist[v] + 1;
                    q.push_back(u);
                }
            }
        }
        for d in dist.iter_mut() {
            if *d != NEVER {
                *d += delay;
            }
        }
        dist
    }
}

// ───────────────────────────── 탐색 ─────────────────────────────

struct Scratch {
    seen: Vec<u32>,
    stamp: u32,
    stack: Vec<usize>,
}

#[derive(Clone)]
struct Cand {
    score: f64,
    path: Vec<usize>,
}
impl PartialEq for Cand {
    fn eq(&self, o: &Self) -> bool {
        self.score.total_cmp(&o.score) == Ordering::Equal
    }
}
impl Eq for Cand {}
impl PartialOrd for Cand {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Cand {
    fn cmp(&self, o: &Self) -> Ordering {
        self.score.total_cmp(&o.score)
    }
}

struct Solver<'a> {
    g: &'a Grid,
    /// weight[t * cells + v] = t턴에 방 v에 도착했을 때 깨끗할 확률 (위치를 알면 0 또는 1)
    weight: Vec<f64>,
    depth: usize,
    suffix: Vec<f64>,
}

struct SolveResult {
    path: Vec<usize>,
    prefix_len: usize,
    proven_optimal: bool,
    checked: usize,
}

impl<'a> Solver<'a> {
    fn w(&self, t: usize, v: usize) -> f64 {
        self.weight[t * self.g.cells + v]
    }

    /// 지금 상태에서 "남은 방을 모두 한 번씩 돌고 보스방에서 끝내는 것" 이
    /// 명백히 불가능한지 빠르게 검사 (true = 아직 가능성 있음)
    fn quick_ok(&self, visited: &[bool], cur: usize, rem: usize, sc: &mut Scratch) -> bool {
        let g = self.g;
        if rem == 0 {
            return cur == g.boss;
        }
        // 1) 체스판 색 검사: 한 칸 움직일 때마다 색이 바뀌므로 남은 칸의 색 개수가 맞아야 함
        let cc = g.color[cur];
        if g.color[g.boss] != cc ^ ((rem % 2) as u8) {
            return false;
        }
        let (mut same, mut diff, mut free) = (1usize, 0usize, 0usize);
        for v in 0..g.cells {
            if !g.open[v] || visited[v] {
                continue;
            }
            free += 1;
            if g.color[v] == cc {
                same += 1;
            } else {
                diff += 1;
            }
            // 2) 막다른 방 검사: 보스방이 아닌 방은 들어오고 나갈 길이 2개 이상 필요
            let d = g.nbr[v].iter().filter(|&&u| !visited[u] || u == cur).count();
            if (v == g.boss && d < 1) || (v != g.boss && d < 2) {
                return false;
            }
        }
        if free != rem || same != rem / 2 + 1 || diff != (rem + 1) / 2 {
            return false;
        }
        // 3) 연결 검사: 남은 방들이 현재 위치와 모두 이어져 있어야 함
        sc.stamp += 1;
        let st = sc.stamp;
        sc.stack.clear();
        sc.stack.push(cur);
        sc.seen[cur] = st;
        let mut reached = 0;
        while let Some(v) = sc.stack.pop() {
            for &u in &g.nbr[v] {
                if !visited[u] && sc.seen[u] != st {
                    sc.seen[u] = st;
                    reached += 1;
                    sc.stack.push(u);
                }
            }
        }
        reached == rem
    }

    /// 앞부분 경로를 전부 훑어서 점수 상위 k개를 모은다.
    #[allow(clippy::too_many_arguments)]
    fn enum_prefix(
        &self,
        cur: usize,
        d: usize,
        score: f64,
        visited: &mut Vec<bool>,
        path: &mut Vec<usize>,
        heap: &mut BinaryHeap<Reverse<Cand>>,
        k: usize,
        sc: &mut Scratch,
    ) {
        if d == self.depth {
            if path.len() == self.g.n_open && cur != self.g.boss {
                return;
            }
            let c = Cand { score, path: path.clone() };
            if heap.len() < k {
                heap.push(Reverse(c));
            } else if heap.peek().map_or(false, |m| score > m.0.score) {
                heap.pop();
                heap.push(Reverse(c));
            }
            return;
        }
        if heap.len() >= k {
            let bound = score + self.suffix[d + 1];
            if bound <= heap.peek().unwrap().0.score + 1e-12 {
                return;
            }
        }
        let nb = self.g.nbr[cur].clone();
        for u in nb {
            if visited[u] {
                continue;
            }
            if u == self.g.boss && path.len() + 1 != self.g.n_open {
                continue;
            }
            visited[u] = true;
            path.push(u);
            let rem = self.g.n_open - path.len();
            if self.quick_ok(visited, u, rem, sc) {
                let s = score + self.w(d + 1, u);
                self.enum_prefix(u, d + 1, s, visited, path, heap, k, sc);
            }
            path.pop();
            visited[u] = false;
        }
    }

    /// 앞부분 이후 나머지 방을 모두 돌고 보스방에서 끝나는 경로 찾기.
    /// Some(true)=찾음, Some(false)=불가능, None=시간(계산량) 초과
    fn complete(
        &self,
        visited: &mut Vec<bool>,
        cur: usize,
        path: &mut Vec<usize>,
        budget: &mut u64,
        sc: &mut Scratch,
    ) -> Option<bool> {
        let g = self.g;
        let rem = g.n_open - path.len();
        if rem == 0 {
            return Some(cur == g.boss);
        }
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        if !self.quick_ok(visited, cur, rem, sc) {
            return Some(false);
        }
        // 다음 칸 후보: 갈 수 있는 길이 적은 방부터 (막다른 곳을 먼저 처리하는 요령)
        let mut moves: Vec<(usize, usize)> = g.nbr[cur]
            .iter()
            .filter(|&&u| !visited[u] && (u != g.boss || rem == 1))
            .map(|&u| {
                let deg = g.nbr[u].iter().filter(|&&x| !visited[x] && x != u).count();
                (deg, u)
            })
            .collect();
        moves.sort();
        for (_, u) in moves {
            visited[u] = true;
            path.push(u);
            match self.complete(visited, u, path, budget, sc) {
                Some(true) => return Some(true),
                None => {
                    path.pop();
                    visited[u] = false;
                    return None;
                }
                Some(false) => {}
            }
            path.pop();
            visited[u] = false;
        }
        Some(false)
    }

    fn solve(&self) -> Option<SolveResult> {
        let g = self.g;
        let mut sc = Scratch { seen: vec![0; g.cells], stamp: 0, stack: vec![] };
        let started = Instant::now();
        for &k in &[2_000usize, 50_000, 1_000_000] {
            let mut heap = BinaryHeap::new();
            let mut visited = vec![false; g.cells];
            visited[g.start] = true;
            let mut path = vec![g.start];
            if !self.quick_ok(&visited, g.start, g.n_open - 1, &mut sc) {
                return None;
            }
            self.enum_prefix(g.start, 0, self.w(0, g.start), &mut visited, &mut path, &mut heap, k, &mut sc);
            let mut cands: Vec<Cand> = heap.into_iter().map(|r| r.0).collect();
            cands.sort_by(|a, b| b.score.total_cmp(&a.score));
            let full_list = cands.len() < k; // 후보 전체를 다 모았는가
            let mut best_unknown: Option<f64> = None;
            for (i, c) in cands.iter().enumerate() {
                let mut vis = vec![false; g.cells];
                for &v in &c.path {
                    vis[v] = true;
                }
                let mut p = c.path.clone();
                let mut budget: u64 = 400_000;
                let last = *p.last().unwrap();
                match self.complete(&mut vis, last, &mut p, &mut budget, &mut sc) {
                    Some(true) => {
                        let proven = best_unknown.map_or(true, |u| u <= c.score + 1e-12);
                        return Some(SolveResult {
                            path: p,
                            prefix_len: c.path.len(),
                            proven_optimal: proven,
                            checked: i + 1,
                        });
                    }
                    Some(false) => {}
                    None => {
                        if best_unknown.is_none() {
                            best_unknown = Some(c.score);
                        }
                    }
                }
                if started.elapsed().as_secs() > 120 {
                    eprintln!("경고: 계산 시간이 2분을 넘어 중단합니다.");
                    return None;
                }
            }
            if full_list {
                return None; // 모든 앞부분을 다 봤는데도 완주 경로 없음
            }
        }
        None
    }
}

// ───────────────────────────── 난수 (외부 라이브러리 없이) ─────────────────────────────

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

// ───────────────────────────── 출력 도우미 ─────────────────────────────

fn disp_width(s: &str) -> usize {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if (0x1100..=0x11FF).contains(&u)
                || (0x3130..=0x318F).contains(&u)
                || (0xAC00..=0xD7A3).contains(&u)
                || (0x4E00..=0x9FFF).contains(&u)
                || (0xFF00..=0xFF60).contains(&u)
            {
                2
            } else {
                1
            }
        })
        .sum()
}

fn pad(s: &str, w: usize) -> String {
    let d = disp_width(s);
    if d >= w {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(w - d))
    }
}

fn print_table(rows: &[Vec<String>]) {
    let cols = rows[0].len();
    let widths: Vec<usize> = (0..cols)
        .map(|c| rows.iter().map(|r| disp_width(&r[c])).max().unwrap_or(0))
        .collect();
    let line: String = widths.iter().map(|w| "-".repeat(w + 2)).collect::<Vec<_>>().join("+");
    for (i, r) in rows.iter().enumerate() {
        let cells: Vec<String> = r.iter().zip(&widths).map(|(s, &w)| format!(" {} ", pad(s, w))).collect();
        println!("{}", cells.join("|"));
        if i == 0 {
            println!("{line}");
        }
    }
}

fn dir_name(g: &Grid, from: usize, to: usize, b_up: bool) -> String {
    let (a0, b0) = g.ab(from);
    let (a1, b1) = g.ab(to);
    if a1 == a0 + 1 {
        "오른쪽 (A+1)".into()
    } else if a1 + 1 == a0 {
        "왼쪽 (A-1)".into()
    } else if b1 == b0 + 1 {
        if b_up { "위 (B+1)".into() } else { "아래 (B+1)".into() }
    } else {
        if b_up { "아래 (B-1)".into() } else { "위 (B-1)".into() }
    }
}

/// 격자 그림 출력. cell_text(v) 가 각 칸 글자(3칸 폭)를 돌려준다.
fn print_grid(g: &Grid, b_up: bool, cell_text: &dyn Fn(usize) -> String) {
    let mut header = String::from("  B\\A ");
    for a in 0..g.w {
        header.push_str(&format!("{a:>4}"));
    }
    println!("{header}");
    let rows: Vec<usize> = if b_up { (0..g.h).rev().collect() } else { (0..g.h).collect() };
    for b in rows {
        let mut line = format!("  {b:>3} ");
        for a in 0..g.w {
            line.push_str(&format!("{:>4}", cell_text(g.idx(a, b))));
        }
        println!("{line}");
    }
}

fn fmt_ab(g: &Grid, v: usize) -> String {
    let (a, b) = g.ab(v);
    format!("({a},{b})")
}

// ───────────────────────────── main ─────────────────────────────

fn main() {
    let opt = parse_args();
    let text = fs::read_to_string(&opt.map_path)
        .unwrap_or_else(|e| die(&format!("지도 파일 '{}' 을 읽을 수 없습니다: {e}", opt.map_path)));
    let map = parse_map(&text);
    let g = Grid::build(&map, opt.diag);

    let random_k = opt.random_k.or(if map.sources.is_empty() { map.random_k } else { None });
    let known_mode = random_k.is_none();
    if known_mode && map.sources.is_empty() {
        die("오염원 위치('오염원 A B')나 개수('오염원개수 K' 또는 --random K)가 필요합니다");
    }

    let n = g.n_open;
    let cells = g.cells;
    println!("=== 악몽침식 경로 계산기 ===");
    println!(
        "지도 {}×{} (들어갈 수 있는 방 {}개), 시작 {}, 보스 {}",
        g.w,
        g.h,
        n,
        fmt_ab(&g, g.start),
        fmt_ab(&g, g.boss)
    );
    println!(
        "규칙: 상하좌우 이동, 오염은 매 턴 {} 1칸씩 확산, 오염 지연 {}턴",
        if opt.diag { "8방향(대각선 포함)으로" } else { "상하좌우로" },
        opt.delay
    );
    println!("판정: 0턴에 시작방에 있고 1칸 이동 = 1턴. '도착 턴 < 오염 시작 턴' 이면 깨끗한 상태로 도착.\n");

    // weight[t][v] 계산
    let mut weight = vec![0.0f64; n * cells];
    let mut known_c: Vec<u32> = vec![];
    let mut sample_cs: Vec<Vec<u32>> = vec![];

    if let Some(k) = random_k {
        let pool: Vec<usize> = (0..cells)
            .filter(|&v| g.open[v] && v != g.start && v != g.boss)
            .collect();
        if k == 0 || k > pool.len() {
            die(&format!("오염원 개수는 1~{} 사이여야 합니다", pool.len()));
        }
        let seed = opt.seed.unwrap_or_else(|| {
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
        });
        let mut rng = Rng(seed | 1);
        println!(
            "모드: 오염원 위치 모름 → 오염원 {k}개를 무작위로 {}번 배치해 시뮬레이션 (씨앗값 {seed})",
            opt.samples
        );
        println!("      (오염원은 시작방·보스방·막힌 칸을 제외한 방 중 무작위)\n");
        // hist[v][c] : 방 v의 오염 턴이 c인 횟수 (c >= n 은 n 으로 묶음)
        let mut hist = vec![0u32; cells * (n + 1)];
        for _ in 0..opt.samples {
            let mut p = pool.clone();
            for i in 0..k {
                let j = i + rng.below(p.len() - i);
                p.swap(i, j);
            }
            let c = g.contam_times(&p[..k], opt.delay);
            for v in 0..cells {
                if g.open[v] {
                    let cc = (c[v] as usize).min(n);
                    hist[v * (n + 1) + cc] += 1;
                }
            }
            sample_cs.push(c);
        }
        for v in 0..cells {
            if !g.open[v] {
                continue;
            }
            // t턴에 깨끗할 확률 = P(오염 턴 > t)
            let mut acc = 0u32;
            for t in (0..n).rev() {
                acc += hist[v * (n + 1) + t + 1];
                weight[t * cells + v] = acc as f64 / opt.samples as f64;
            }
        }
    } else {
        let src: Vec<usize> = map.sources.iter().map(|&(a, b)| g.idx(a, b)).collect();
        known_c = g.contam_times(&src, opt.delay);
        println!("모드: 오염원 위치를 앎 → 정확한 최적 경로 탐색");
        println!("오염원: {}\n", map.sources.iter().map(|&(a, b)| format!("({a},{b})")).collect::<Vec<_>>().join(", "));
        println!("[각 방이 오염되는 턴]  XX=오염원, ##=막힘, --=오염 안 됨, S=시작, B=보스");
        print_grid(&g, opt.b_up, &|v| {
            if !g.open[v] {
                "##".into()
            } else if known_c[v] == opt.delay && src.contains(&v) {
                "XX".into()
            } else {
                let base = if known_c[v] == NEVER { "--".to_string() } else { known_c[v].to_string() };
                if v == g.start {
                    format!("S{base}")
                } else if v == g.boss {
                    format!("B{base}")
                } else {
                    base
                }
            }
        });
        println!();
        for t in 0..n {
            for v in 0..cells {
                if g.open[v] && (t as u32) < known_c[v] {
                    weight[t * cells + v] = 1.0;
                }
            }
        }
    }

    // 탐색 깊이 결정: 깨끗할 가능성이 남아 있는 마지막 턴까지
    let max_t = (0..n)
        .rev()
        .find(|&t| (0..cells).any(|v| g.open[v] && weight[t * cells + v] > 0.0))
        .unwrap_or(0);
    let depth = max_t.min(n - 1).min(opt.depth_cap);
    let truncated = max_t.min(n - 1) > depth;
    let mut suffix = vec![0.0f64; depth + 2];
    for t in (0..=depth).rev() {
        let m = (0..cells).filter(|&v| g.open[v]).map(|v| weight[t * cells + v]).fold(0.0, f64::max);
        suffix[t] = suffix[t + 1] + m;
    }

    let solver = Solver { g: &g, weight, depth, suffix };
    let t0 = Instant::now();
    let res = match solver.solve() {
        Some(r) => r,
        None => {
            println!("결과: 모든 방을 한 번씩 거쳐 보스방에서 끝나는 경로를 찾지 못했습니다.");
            println!("      (시작방·보스방 위치나 막힌 칸 때문에 '한붓그리기' 가 불가능한 지도일 수 있습니다)");
            process::exit(2);
        }
    };
    let path = &res.path;

    // 자체 검증: 모든 방을 정확히 한 번, 매번 인접한 칸으로, 시작방에서 시작해 보스방에서 끝
    {
        let mut seen = vec![false; cells];
        let ok = path.len() == n
            && path[0] == g.start
            && *path.last().unwrap() == g.boss
            && path.iter().all(|&v| g.open[v] && !std::mem::replace(&mut seen[v], true))
            && path.windows(2).all(|p| g.nbr[p[0]].contains(&p[1]));
        if !ok {
            die("내부 오류: 계산된 경로가 규칙에 맞지 않습니다");
        }
    }

    // ── 결과 표 ──
    println!("[추천 경로] 계산 시간 {:.2}초", t0.elapsed().as_secs_f64());
    let mut rows = vec![if known_mode {
        vec!["단계", "턴", "이동 방향", "도착 방", "오염 시작", "상태", "깨끗 누적"]
    } else {
        vec!["단계", "턴", "이동 방향", "도착 방", "깨끗할 확률", "기대 누적"]
    }
    .into_iter()
    .map(String::from)
    .collect::<Vec<_>>()];

    let mut cum = 0.0f64;
    for (t, &v) in path.iter().enumerate() {
        let w = solver.w(t, v);
        cum += w;
        let mv = if t == 0 { "출발 (시작방)".to_string() } else { dir_name(&g, path[t - 1], v, opt.b_up) };
        let mut room = fmt_ab(&g, v);
        if v == g.boss {
            room.push_str(" 보스");
        }
        if known_mode {
            let c = known_c[v];
            rows.push(vec![
                t.to_string(),
                t.to_string(),
                mv,
                room,
                if c == NEVER { "없음".into() } else { format!("{c}턴") },
                if w > 0.5 { "깨끗".into() } else { "오염".into() },
                format!("{}", cum as usize),
            ]);
        } else {
            rows.push(vec![
                t.to_string(),
                t.to_string(),
                mv,
                room,
                format!("{:.1}%", w * 100.0),
                format!("{cum:.2}"),
            ]);
        }
    }
    print_table(&rows);
    println!();

    // 경로 지도
    let mut order = vec![usize::MAX; cells];
    for (t, &v) in path.iter().enumerate() {
        order[v] = t;
    }
    if known_mode {
        println!("[경로 지도] 숫자=도착 턴, 뒤의 o=깨끗하게 도착, x=오염된 뒤 도착, ##=막힘");
    } else {
        println!("[경로 지도] 숫자=도착 턴, ##=막힘");
    }
    print_grid(&g, opt.b_up, &|v| {
        if !g.open[v] {
            "##".into()
        } else if known_mode {
            let t = order[v];
            format!("{t}{}", if solver.w(t, v) > 0.5 { "o" } else { "x" })
        } else {
            order[v].to_string()
        }
    });
    println!();

    // ── 요약 ──
    println!("[요약]");
    if known_mode {
        let clean = cum as usize;
        let clean_steps: Vec<String> = path
            .iter()
            .enumerate()
            .filter(|&(t, &v)| solver.w(t, v) > 0.5)
            .map(|(_, &v)| fmt_ab(&g, v))
            .collect();
        println!("오염 전에 들어간 방: {clean}칸 (시작방 포함) / {}칸 (시작방 제외)", clean.saturating_sub(1));
        println!("깨끗하게 지난 방 순서: {}", clean_steps.join(" → "));
        if res.proven_optimal && !truncated {
            println!("판정: 이 지도·규칙에서 이 값이 최댓값입니다 (모든 가능한 앞부분 경로를 비교함).");
        } else {
            println!("판정: 좋은 경로를 찾았지만, 계산량 제한 때문에 최댓값이라고 단정할 수는 없습니다.");
        }
    } else {
        let mut counts: Vec<usize> = sample_cs
            .iter()
            .map(|c| path.iter().enumerate().filter(|&(t, &v)| (t as u32) < c[v]).count())
            .collect();
        counts.sort();
        let mean = counts.iter().sum::<usize>() as f64 / counts.len() as f64;
        let pct = |p: f64| counts[((counts.len() - 1) as f64 * p) as usize];
        println!(
            "이 경로로 갔을 때 오염 전에 들어가는 방 (시작방 포함, {}회 시뮬레이션):",
            counts.len()
        );
        println!(
            "  평균 {mean:.2}칸 | 최소 {} | 하위25% {} | 중간값 {} | 상위25% {} | 최대 {}",
            counts[0],
            pct(0.25),
            pct(0.5),
            pct(0.75),
            counts[counts.len() - 1]
        );
        println!("  분포:");
        let maxc = *counts.last().unwrap();
        for k in counts[0]..=maxc {
            let cnt = counts.iter().filter(|&&x| x == k).count();
            if cnt == 0 {
                continue;
            }
            let ratio = cnt as f64 / counts.len() as f64;
            println!("   {k:>3}칸: {:>5.1}% {}", ratio * 100.0, "■".repeat((ratio * 50.0).round() as usize));
        }
        if res.proven_optimal && !truncated {
            println!("판정: 시뮬레이션한 배치들 기준으로 평균이 가장 높은 경로입니다.");
        } else {
            println!("판정: 평균이 높은 경로지만, 계산량 제한 때문에 최고라고 단정할 수는 없습니다.");
        }
    }
    if truncated {
        println!(
            "참고: 앞부분 {}턴까지만 비교했습니다 (--depth 로 늘릴 수 있지만 계산이 오래 걸릴 수 있음).",
            depth
        );
    }
    println!(
        "(내부 정보: 앞부분 {}칸까지 비교, 완주 가능성 확인한 후보 {}개)",
        res.prefix_len, res.checked
    );
}
