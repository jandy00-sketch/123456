//! 악몽침식 경로 계산 엔진 (명령줄 버전과 GUI 버전이 함께 사용)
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
use std::collections::{BinaryHeap, VecDeque};
use std::time::Instant;

pub const NEVER: u32 = u32::MAX;

// ───────────────────────────── 설정 ─────────────────────────────

#[derive(Clone, Debug)]
pub struct Config {
    pub w: usize,
    pub h: usize,
    pub start: (usize, usize),
    pub boss: (usize, usize),
    pub sources: Vec<(usize, usize)>,
    pub blocked: Vec<(usize, usize)>,
    /// Some(k) 이면 오염원 위치를 모르는 무작위 모드 (sources 무시)
    pub random_k: Option<usize>,
    pub samples: usize,
    pub seed: u64,
    pub diag: bool,
    pub delay: u32,
    pub depth_cap: usize,
}

/// 지도 텍스트 파일 해석 결과
pub struct MapDef {
    pub w: usize,
    pub h: usize,
    pub start: Option<(usize, usize)>,
    pub boss: Option<(usize, usize)>,
    pub sources: Vec<(usize, usize)>,
    pub blocked: Vec<(usize, usize)>,
    pub random_k: Option<usize>,
}

pub fn parse_map(text: &str) -> Result<MapDef, String> {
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
        let ln = ln + 1;
        let line = raw.split('#').next().unwrap_or("");
        let cleaned: String = line
            .chars()
            .map(|c| if matches!(c, '(' | ')' | ',' | ':' | '=') { ' ' } else { c })
            .collect();
        let toks: Vec<&str> = cleaned.split_whitespace().collect();
        if toks.is_empty() {
            continue;
        }
        let key = toks[0].trim_start_matches('\u{feff}').to_lowercase();
        let mut nums = Vec::new();
        for t in &toks[1..] {
            nums.push(
                t.parse::<usize>()
                    .map_err(|_| format!("{ln}번째 줄: '{t}' 는 0 이상의 숫자가 아닙니다"))?,
            );
        }
        let need = |n: usize| -> Result<(), String> {
            if nums.len() != n {
                Err(format!("{ln}번째 줄: 숫자가 {n}개 필요합니다: {raw}"))
            } else {
                Ok(())
            }
        };
        let pairs = || -> Result<Vec<(usize, usize)>, String> {
            if nums.is_empty() || nums.len() % 2 != 0 {
                return Err(format!("{ln}번째 줄: 좌표는 (A,B) 쌍으로 적어야 합니다: {raw}"));
            }
            Ok(nums.chunks(2).map(|c| (c[0], c[1])).collect())
        };
        match key.as_str() {
            "크기" | "size" => {
                need(2)?;
                m.w = nums[0];
                m.h = nums[1];
            }
            "시작" | "시작방" | "start" => {
                need(2)?;
                m.start = Some((nums[0], nums[1]));
            }
            "보스" | "보스방" | "boss" => {
                need(2)?;
                m.boss = Some((nums[0], nums[1]));
            }
            "오염원" | "source" | "sources" => m.sources.extend(pairs()?),
            "막힘" | "벽" | "blocked" | "wall" => m.blocked.extend(pairs()?),
            "오염원개수" | "오염원수" | "random" => {
                need(1)?;
                m.random_k = Some(nums[0]);
            }
            _ => return Err(format!("{ln}번째 줄: 알 수 없는 항목 '{}'", toks[0])),
        }
    }
    if m.w == 0 || m.h == 0 {
        return Err("지도 파일에 '크기 가로 세로' 가 필요합니다".into());
    }
    Ok(m)
}

/// 설정을 지도 텍스트 파일 형식으로 변환 (GUI 저장용)
pub fn config_to_map_text(c: &Config) -> String {
    let mut s = String::from("# 악몽침식 경로 계산기 지도 파일\n");
    s += &format!("크기 {} {}\n", c.w, c.h);
    s += &format!("시작 ({},{})\n", c.start.0, c.start.1);
    s += &format!("보스 ({},{})\n", c.boss.0, c.boss.1);
    if let Some(k) = c.random_k {
        s += &format!("오염원개수 {k}\n");
    } else {
        for p in &c.sources {
            s += &format!("오염원 ({},{})\n", p.0, p.1);
        }
    }
    for p in &c.blocked {
        s += &format!("막힘 ({},{})\n", p.0, p.1);
    }
    s
}

// ───────────────────────────── 격자 ─────────────────────────────

pub struct Grid {
    pub w: usize,
    pub h: usize,
    pub cells: usize,
    pub n_open: usize,
    pub open: Vec<bool>,
    pub nbr: Vec<Vec<usize>>,        // 이동 가능한 이웃 (상하좌우)
    pub spread_nbr: Vec<Vec<usize>>, // 오염이 퍼지는 이웃
    pub color: Vec<u8>,              // 체스판 색 (짝/홀)
    pub start: usize,
    pub boss: usize,
}

impl Grid {
    pub fn idx(&self, a: usize, b: usize) -> usize {
        b * self.w + a
    }
    pub fn ab(&self, v: usize) -> (usize, usize) {
        (v % self.w, v / self.w)
    }

    pub fn build(c: &Config) -> Result<Grid, String> {
        let (w, h) = (c.w, c.h);
        if w == 0 || h == 0 {
            return Err("지도 크기는 1 이상이어야 합니다".into());
        }
        let cells = w * h;
        let inside = |p: (usize, usize), what: &str| -> Result<(), String> {
            if p.0 >= w || p.1 >= h {
                Err(format!(
                    "{what} ({},{}) 가 지도 밖입니다 (A는 0~{}, B는 0~{})",
                    p.0,
                    p.1,
                    w - 1,
                    h - 1
                ))
            } else {
                Ok(())
            }
        };
        let mut open = vec![true; cells];
        for &p in &c.blocked {
            inside(p, "막힌 칸")?;
            open[p.1 * w + p.0] = false;
        }
        inside(c.start, "시작방")?;
        inside(c.boss, "보스방")?;
        if c.random_k.is_none() {
            for &p in &c.sources {
                inside(p, "오염원")?;
                if !open[p.1 * w + p.0] {
                    return Err(format!("오염원 ({},{}) 이 막힌 칸 위에 있습니다", p.0, p.1));
                }
            }
        }
        let s = c.start.1 * w + c.start.0;
        let bo = c.boss.1 * w + c.boss.0;
        if !open[s] || !open[bo] {
            return Err("시작방/보스방이 막힌 칸으로 지정되어 있습니다".into());
        }
        if s == bo && open.iter().filter(|&&x| x).count() > 1 {
            return Err("시작방과 보스방이 같은 칸입니다".into());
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
                    if !is_diag || c.diag {
                        spread_nbr[v].push(u);
                    }
                }
            }
        }
        let n_open = open.iter().filter(|&&x| x).count();
        Ok(Grid { w, h, cells, n_open, open, nbr, spread_nbr, color, start: s, boss: bo })
    }

    /// 각 방이 오염되는 턴. 도달 불가하면 NEVER.
    pub fn contam_times(&self, sources: &[usize], delay: u32) -> Vec<u32> {
        let mut dist = vec![NEVER; self.cells];
        let mut q = VecDeque::new();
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

    /// 이동 방향 이름
    pub fn dir_name(&self, from: usize, to: usize, b_up: bool) -> &'static str {
        let (a0, b0) = self.ab(from);
        let (a1, b1) = self.ab(to);
        if a1 == a0 + 1 {
            "오른쪽 (A+1)"
        } else if a1 + 1 == a0 {
            "왼쪽 (A-1)"
        } else if b1 == b0 + 1 {
            if b_up { "위 (B+1)" } else { "아래 (B+1)" }
        } else if b_up {
            "아래 (B-1)"
        } else {
            "위 (B-1)"
        }
    }

    pub fn fmt_ab(&self, v: usize) -> String {
        let (a, b) = self.ab(v);
        format!("({a},{b})")
    }
}

// ───────────────────────────── 탐색 ─────────────────────────────

struct Scratch {
    seen: Vec<u32>,
    stamp: u32,
    stack: Vec<usize>,
}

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
    weight: &'a [f64],
    depth: usize,
    suffix: Vec<f64>,
}

struct SolveResult {
    path: Vec<usize>,
    prefix_len: usize,
    proven_optimal: bool,
    checked: usize,
}

impl Solver<'_> {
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
            } else if heap.peek().is_some_and(|m| score > m.0.score) {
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
        for i in 0..self.g.nbr[cur].len() {
            let u = self.g.nbr[cur][i];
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
    /// Some(true)=찾음, Some(false)=불가능, None=계산량 초과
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
        if g.n_open == 1 {
            return Some(SolveResult { path: vec![g.start], prefix_len: 1, proven_optimal: true, checked: 0 });
        }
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
                        let proven = best_unknown.is_none_or(|u| u <= c.score + 1e-12);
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

pub struct Rng(pub u64);
impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

pub fn time_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
}

// ───────────────────────────── 전체 실행 ─────────────────────────────

/// 경로의 한 단계
pub struct Step {
    pub turn: usize,
    pub cell: usize,
    /// 깨끗하게 도착할 확률 (위치를 알면 0 또는 1)
    pub clean_prob: f64,
    /// 누적 (기대) 깨끗한 방 수
    pub cum: f64,
}

pub struct Report {
    pub grid: Grid,
    pub steps: Vec<Step>,
    pub known_mode: bool,
    /// 위치를 알 때: 각 방의 오염 턴
    pub contam: Vec<u32>,
    /// 오염원 칸 (위치를 알 때)
    pub source_cells: Vec<usize>,
    /// 무작위 모드: 시뮬레이션마다 이 경로로 깨끗하게 지난 방 수
    pub sample_counts: Vec<usize>,
    pub proven_optimal: bool,
    pub truncated: bool,
    pub depth: usize,
    pub prefix_len: usize,
    pub checked: usize,
    pub elapsed_secs: f64,
}

impl Report {
    pub fn clean_total(&self) -> f64 {
        self.steps.last().map_or(0.0, |s| s.cum)
    }
}

pub fn run(cfg: &Config) -> Result<Report, String> {
    let t0 = Instant::now();
    let g = Grid::build(cfg)?;
    let n = g.n_open;
    let cells = g.cells;
    let known_mode = cfg.random_k.is_none();
    if known_mode && cfg.sources.is_empty() {
        return Err("오염원을 1개 이상 지정하거나, 무작위 모드(오염원 개수)를 선택하세요".into());
    }

    let mut weight = vec![0.0f64; n * cells];
    let mut contam: Vec<u32> = vec![];
    let mut source_cells: Vec<usize> = vec![];
    let mut sample_cs: Vec<Vec<u32>> = vec![];

    if let Some(k) = cfg.random_k {
        let pool: Vec<usize> = (0..cells).filter(|&v| g.open[v] && v != g.start && v != g.boss).collect();
        if k == 0 || k > pool.len() {
            return Err(format!("오염원 개수는 1~{} 사이여야 합니다", pool.len()));
        }
        let samples = cfg.samples.max(1);
        let mut rng = Rng(cfg.seed | 1);
        // hist[v][c] : 방 v의 오염 턴이 c인 횟수 (c >= n 은 n 으로 묶음)
        let mut hist = vec![0u32; cells * (n + 1)];
        let mut p = pool.clone();
        for _ in 0..samples {
            for i in 0..k {
                let j = i + rng.below(p.len() - i);
                p.swap(i, j);
            }
            let c = g.contam_times(&p[..k], cfg.delay);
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
                weight[t * cells + v] = acc as f64 / samples as f64;
            }
        }
    } else {
        source_cells = cfg.sources.iter().map(|&(a, b)| g.idx(a, b)).collect();
        contam = g.contam_times(&source_cells, cfg.delay);
        for t in 0..n {
            for v in 0..cells {
                if g.open[v] && (t as u32) < contam[v] {
                    weight[t * cells + v] = 1.0;
                }
            }
        }
    }

    // 탐색 깊이: 깨끗할 가능성이 남아 있는 마지막 턴까지
    let max_t = (0..n)
        .rev()
        .find(|&t| (0..cells).any(|v| g.open[v] && weight[t * cells + v] > 0.0))
        .unwrap_or(0);
    let depth = max_t.min(n - 1).min(cfg.depth_cap.max(1));
    let truncated = max_t.min(n - 1) > depth;
    let mut suffix = vec![0.0f64; depth + 2];
    for t in (0..=depth).rev() {
        let m = (0..cells).filter(|&v| g.open[v]).map(|v| weight[t * cells + v]).fold(0.0, f64::max);
        suffix[t] = suffix[t + 1] + m;
    }

    let solver = Solver { g: &g, weight: &weight, depth, suffix };
    let res = solver.solve().ok_or_else(|| {
        "모든 방을 한 번씩 거쳐 보스방에서 끝나는 경로를 찾지 못했습니다.\n\
         (시작방·보스방 위치나 막힌 칸 때문에 '한붓그리기' 가 불가능한 지도일 수 있습니다.\n\
          예: 방 개수가 짝수인데 시작방과 보스방이 체스판에서 같은 색이면 불가능)"
            .to_string()
    })?;
    let path = res.path;

    // 자체 검증: 모든 방을 정확히 한 번, 매번 인접한 칸으로, 시작방에서 시작해 보스방에서 끝
    {
        let mut seen = vec![false; cells];
        let ok = path.len() == n
            && path[0] == g.start
            && *path.last().unwrap() == g.boss
            && path.iter().all(|&v| g.open[v] && !std::mem::replace(&mut seen[v], true))
            && path.windows(2).all(|p| g.nbr[p[0]].contains(&p[1]));
        if !ok {
            return Err("내부 오류: 계산된 경로가 규칙에 맞지 않습니다".into());
        }
    }

    let mut cum = 0.0;
    let steps: Vec<Step> = path
        .iter()
        .enumerate()
        .map(|(t, &v)| {
            let p = weight[t * cells + v];
            cum += p;
            Step { turn: t, cell: v, clean_prob: p, cum }
        })
        .collect();

    let sample_counts: Vec<usize> = sample_cs
        .iter()
        .map(|c| path.iter().enumerate().filter(|&(t, &v)| (t as u32) < c[v]).count())
        .collect();

    Ok(Report {
        grid: g,
        steps,
        known_mode,
        contam,
        source_cells,
        sample_counts,
        proven_optimal: res.proven_optimal,
        truncated,
        depth,
        prefix_len: res.prefix_len,
        checked: res.checked,
        elapsed_secs: t0.elapsed().as_secs_f64(),
    })
}
