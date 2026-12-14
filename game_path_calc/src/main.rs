//! 악몽침식 경로 계산기 - 명령줄 버전
//! (계산 엔진은 lib.rs, 창으로 쓰는 버전은 src/bin/gui.rs)

use game_path_calc::{Config, Grid, NEVER, Report, parse_map, run, time_seed};
use std::fs;
use std::process;

fn die(msg: &str) -> ! {
    eprintln!("오류: {msg}");
    process::exit(1);
}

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
    if d >= w { s.to_string() } else { format!("{s}{}", " ".repeat(w - d)) }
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

/// 격자 그림 출력. cell_text(v) 가 각 칸 글자를 돌려준다.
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

// ───────────────────────────── main ─────────────────────────────

fn main() {
    let opt = parse_args();
    let text = fs::read_to_string(&opt.map_path)
        .unwrap_or_else(|e| die(&format!("지도 파일 '{}' 을 읽을 수 없습니다: {e}", opt.map_path)));
    let map = parse_map(&text).unwrap_or_else(|e| die(&e));

    let random_k = opt.random_k.or(if map.sources.is_empty() { map.random_k } else { None });
    let seed = opt.seed.unwrap_or_else(time_seed);
    let cfg = Config {
        w: map.w,
        h: map.h,
        start: map.start.unwrap_or_else(|| die("지도 파일에 '시작 A B' 가 필요합니다")),
        boss: map.boss.unwrap_or_else(|| die("지도 파일에 '보스 A B' 가 필요합니다")),
        sources: map.sources.clone(),
        blocked: map.blocked.clone(),
        random_k,
        samples: opt.samples,
        seed,
        diag: opt.diag,
        delay: opt.delay,
        depth_cap: opt.depth_cap,
    };

    println!("=== 악몽침식 경로 계산기 ===");
    let rep: Report = match run(&cfg) {
        Ok(r) => r,
        Err(e) => {
            println!("결과: {e}");
            process::exit(2);
        }
    };
    let g = &rep.grid;
    let b_up = opt.b_up;
    println!(
        "지도 {}×{} (들어갈 수 있는 방 {}개), 시작 {}, 보스 {}",
        g.w,
        g.h,
        g.n_open,
        g.fmt_ab(g.start),
        g.fmt_ab(g.boss)
    );
    println!(
        "규칙: 상하좌우 이동, 오염은 매 턴 {} 1칸씩 확산, 오염 지연 {}턴",
        if cfg.diag { "8방향(대각선 포함)으로" } else { "상하좌우로" },
        cfg.delay
    );
    println!("판정: 0턴에 시작방에 있고 1칸 이동 = 1턴. '도착 턴 < 오염 시작 턴' 이면 깨끗한 상태로 도착.\n");

    if let Some(k) = random_k {
        println!(
            "모드: 오염원 위치 모름 → 오염원 {k}개를 무작위로 {}번 배치해 시뮬레이션 (씨앗값 {seed})",
            cfg.samples
        );
        println!("      (오염원은 시작방·보스방·막힌 칸을 제외한 방 중 무작위)\n");
    } else {
        println!("모드: 오염원 위치를 앎 → 정확한 최적 경로 탐색");
        println!(
            "오염원: {}\n",
            cfg.sources.iter().map(|&(a, b)| format!("({a},{b})")).collect::<Vec<_>>().join(", ")
        );
        println!("[각 방이 오염되는 턴]  XX=오염원, ##=막힘, --=오염 안 됨, S=시작, B=보스");
        print_grid(g, b_up, &|v| {
            if !g.open[v] {
                "##".into()
            } else if rep.source_cells.contains(&v) {
                "XX".into()
            } else {
                let c = rep.contam[v];
                let base = if c == NEVER { "--".to_string() } else { c.to_string() };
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
    }

    // ── 결과 표 ──
    println!("[추천 경로] 계산 시간 {:.2}초", rep.elapsed_secs);
    let header: Vec<&str> = if rep.known_mode {
        vec!["단계", "턴", "이동 방향", "도착 방", "오염 시작", "상태", "깨끗 누적"]
    } else {
        vec!["단계", "턴", "이동 방향", "도착 방", "깨끗할 확률", "기대 누적"]
    };
    let mut rows = vec![header.into_iter().map(String::from).collect::<Vec<_>>()];
    for (i, s) in rep.steps.iter().enumerate() {
        let v = s.cell;
        let mv = if i == 0 { "출발 (시작방)".to_string() } else { g.dir_name(rep.steps[i - 1].cell, v, b_up).to_string() };
        let mut room = g.fmt_ab(v);
        if v == g.boss {
            room.push_str(" 보스");
        }
        if rep.known_mode {
            let c = rep.contam[v];
            rows.push(vec![
                s.turn.to_string(),
                s.turn.to_string(),
                mv,
                room,
                if c == NEVER { "없음".into() } else { format!("{c}턴") },
                if s.clean_prob > 0.5 { "깨끗".into() } else { "오염".into() },
                format!("{}", s.cum.round() as usize),
            ]);
        } else {
            rows.push(vec![
                s.turn.to_string(),
                s.turn.to_string(),
                mv,
                room,
                format!("{:.1}%", s.clean_prob * 100.0),
                format!("{:.2}", s.cum),
            ]);
        }
    }
    print_table(&rows);
    println!();

    // 경로 지도
    let mut order = vec![usize::MAX; g.cells];
    let mut clean = vec![false; g.cells];
    for s in &rep.steps {
        order[s.cell] = s.turn;
        clean[s.cell] = s.clean_prob > 0.5;
    }
    if rep.known_mode {
        println!("[경로 지도] 숫자=도착 턴, 뒤의 o=깨끗하게 도착, x=오염된 뒤 도착, ##=막힘");
    } else {
        println!("[경로 지도] 숫자=도착 턴, ##=막힘");
    }
    print_grid(g, b_up, &|v| {
        if !g.open[v] {
            "##".into()
        } else if rep.known_mode {
            format!("{}{}", order[v], if clean[v] { "o" } else { "x" })
        } else {
            order[v].to_string()
        }
    });
    println!();

    // ── 요약 ──
    println!("[요약]");
    if rep.known_mode {
        let total = rep.clean_total().round() as usize;
        let clean_steps: Vec<String> =
            rep.steps.iter().filter(|s| s.clean_prob > 0.5).map(|s| g.fmt_ab(s.cell)).collect();
        println!("오염 전에 들어간 방: {total}칸 (시작방 포함) / {}칸 (시작방 제외)", total.saturating_sub(1));
        println!("깨끗하게 지난 방 순서: {}", clean_steps.join(" → "));
        if rep.proven_optimal && !rep.truncated {
            println!("판정: 이 지도·규칙에서 이 값이 최댓값입니다 (모든 가능한 앞부분 경로를 비교함).");
        } else {
            println!("판정: 좋은 경로를 찾았지만, 계산량 제한 때문에 최댓값이라고 단정할 수는 없습니다.");
        }
    } else {
        let mut counts = rep.sample_counts.clone();
        counts.sort();
        let mean = counts.iter().sum::<usize>() as f64 / counts.len() as f64;
        let pct = |p: f64| counts[((counts.len() - 1) as f64 * p) as usize];
        println!("이 경로로 갔을 때 오염 전에 들어가는 방 (시작방 포함, {}회 시뮬레이션):", counts.len());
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
        if rep.proven_optimal && !rep.truncated {
            println!("판정: 시뮬레이션한 배치들 기준으로 평균이 가장 높은 경로입니다.");
        } else {
            println!("판정: 평균이 높은 경로지만, 계산량 제한 때문에 최고라고 단정할 수는 없습니다.");
        }
    }
    if rep.truncated {
        println!(
            "참고: 앞부분 {}턴까지만 비교했습니다 (--depth 로 늘릴 수 있지만 계산이 오래 걸릴 수 있음).",
            rep.depth
        );
    }
    println!("(내부 정보: 앞부분 {}칸까지 비교, 완주 가능성 확인한 후보 {}개)", rep.prefix_len, rep.checked);
}
