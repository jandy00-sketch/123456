//! 악몽침식 경로 계산기 - 창(GUI) 버전
//!
//! 격자를 마우스로 클릭해 시작방·보스방·침식(오염원)·막힌 칸을 찍고
//! [계산하기] 를 누르면 추천 경로를 지도와 표로 보여 준다.

// Windows 에서 실행할 때 뒤에 검은 명령 창이 같이 뜨지 않게 함
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, vec2};
use game_path_calc::{Config, Grid, NEVER, Report, config_to_map_text, parse_map, run, time_seed};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Start,
    Boss,
    Source,
    Wall,
    Erase,
}

struct App {
    w: usize,
    h: usize,
    start: (usize, usize),
    boss: (usize, usize),
    sources: BTreeSet<(usize, usize)>,
    walls: BTreeSet<(usize, usize)>,
    tool: Tool,
    random_mode: bool,
    random_k: usize,
    samples: usize,
    seed: u64,
    fix_seed: bool,
    diag: bool,
    delay: u32,
    b_up: bool,
    file_path: String,

    result: Option<Report>,
    result_seed: Option<u64>,
    error: Option<String>,
    status: String,
    running: Option<Receiver<Result<Report, String>>>,
    hover: Option<(usize, usize)>,
}

impl App {
    fn new() -> Self {
        let mut a = App {
            w: 8,
            h: 8,
            start: (0, 0),
            boss: (7, 7),
            sources: BTreeSet::new(),
            walls: BTreeSet::new(),
            tool: Tool::Source,
            random_mode: false,
            random_k: 3,
            samples: 3000,
            seed: 42,
            fix_seed: false,
            diag: false,
            delay: 0,
            b_up: false,
            file_path: "내지도.txt".into(),
            result: None,
            result_seed: None,
            error: None,
            status: String::new(),
            running: None,
            hover: None,
        };
        a.load_example();
        a
    }

    fn load_example(&mut self) {
        self.w = 8;
        self.h = 8;
        self.start = (3, 4);
        self.boss = (7, 7);
        self.sources = [(0, 1), (2, 0), (6, 0)].into_iter().collect();
        self.walls.clear();
        self.random_mode = false;
        self.changed();
        self.status = "예시 지도를 불러왔습니다 (8×8, 시작 (3,4), 보스 (7,7), 침식 3곳)".into();
    }

    /// 지도나 규칙이 바뀌면 이전 결과는 무효
    fn changed(&mut self) {
        self.result = None;
        self.error = None;
    }

    fn config(&self) -> Config {
        Config {
            w: self.w,
            h: self.h,
            start: self.start,
            boss: self.boss,
            sources: self.sources.iter().copied().collect(),
            blocked: self.walls.iter().copied().collect(),
            random_k: if self.random_mode { Some(self.random_k) } else { None },
            samples: self.samples,
            seed: self.seed,
            diag: self.diag,
            delay: self.delay,
            depth_cap: 16,
        }
    }

    fn resize(&mut self, w: usize, h: usize) {
        self.w = w;
        self.h = h;
        let clamp = |p: (usize, usize)| (p.0.min(w - 1), p.1.min(h - 1));
        self.start = clamp(self.start);
        self.boss = clamp(self.boss);
        if self.start == self.boss {
            self.boss = if self.start == (w - 1, h - 1) { (0, 0) } else { (w - 1, h - 1) };
        }
        self.sources.retain(|p| p.0 < w && p.1 < h);
        self.walls.retain(|p| p.0 < w && p.1 < h);
        self.walls.remove(&self.start);
        self.walls.remove(&self.boss);
        self.changed();
    }

    fn apply_tool(&mut self, tool: Tool, p: (usize, usize)) {
        match tool {
            Tool::Start => {
                if p == self.boss {
                    self.status = "보스방과 같은 칸에는 시작방을 둘 수 없습니다".into();
                    return;
                }
                self.start = p;
                self.walls.remove(&p);
                self.sources.remove(&p);
            }
            Tool::Boss => {
                if p == self.start {
                    self.status = "시작방과 같은 칸에는 보스방을 둘 수 없습니다".into();
                    return;
                }
                self.boss = p;
                self.walls.remove(&p);
                self.sources.remove(&p);
            }
            Tool::Source => {
                if p == self.start || p == self.boss {
                    self.status = "시작방·보스방에는 침식을 둘 수 없습니다".into();
                    return;
                }
                if !self.sources.remove(&p) {
                    self.sources.insert(p);
                    self.walls.remove(&p);
                }
            }
            Tool::Wall => {
                if p == self.start || p == self.boss {
                    self.status = "시작방·보스방은 막을 수 없습니다".into();
                    return;
                }
                if !self.walls.remove(&p) {
                    self.walls.insert(p);
                    self.sources.remove(&p);
                }
            }
            Tool::Erase => {
                self.sources.remove(&p);
                self.walls.remove(&p);
            }
        }
        self.status.clear();
        self.changed();
    }

    fn start_compute(&mut self, ctx: &egui::Context) {
        if !self.fix_seed {
            self.seed = time_seed() % 1_000_000;
        }
        let cfg = self.config();
        self.result_seed = Some(cfg.seed);
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = run(&cfg);
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.running = Some(rx);
        self.result = None;
        self.error = None;
        self.status = "계산 중...".into();
    }

    fn load_file(&mut self, path: &std::path::Path) {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                self.status = format!("파일을 읽지 못했습니다: {e}");
                return;
            }
        };
        match parse_map(&text) {
            Ok(m) => {
                if m.w < 2 || m.h < 2 || m.w > 20 || m.h > 20 {
                    self.status = "이 화면에서는 가로·세로 2~20칸 지도만 다룰 수 있습니다".into();
                    return;
                }
                self.w = m.w;
                self.h = m.h;
                self.start = m.start.unwrap_or((0, 0));
                self.boss = m.boss.unwrap_or((m.w - 1, m.h - 1));
                self.sources = m.sources.iter().copied().collect();
                self.walls = m.blocked.iter().copied().collect();
                if m.sources.is_empty() {
                    if let Some(k) = m.random_k {
                        self.random_mode = true;
                        self.random_k = k;
                    }
                } else {
                    self.random_mode = false;
                }
                let (w, h) = (self.w, self.h);
                self.resize(w, h);
                self.status = format!("불러왔습니다: {}", path.display());
            }
            Err(e) => self.status = format!("지도 파일 오류: {e}"),
        }
    }

    fn save_file(&mut self) {
        let text = config_to_map_text(&self.config());
        match std::fs::write(&self.file_path, text) {
            Ok(_) => {
                let full = std::fs::canonicalize(&self.file_path)
                    .map(|p| p.display().to_string())
                    .unwrap_or(self.file_path.clone());
                self.status = format!("저장했습니다: {full}");
            }
            Err(e) => self.status = format!("저장하지 못했습니다: {e}"),
        }
    }

    // ───────────── 왼쪽: 설정 ─────────────
    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let running = self.running.is_some();
        ui.add_enabled_ui(!running, |ui| {
            ui.heading("지도 설정");
            ui.add_space(4.0);
            let (mut w, mut h) = (self.w, self.h);
            ui.horizontal(|ui| {
                ui.label("가로(A)");
                ui.add(egui::DragValue::new(&mut w).range(2..=20));
                ui.label("세로(B)");
                ui.add(egui::DragValue::new(&mut h).range(2..=20));
            });
            if (w, h) != (self.w, self.h) {
                self.resize(w, h);
            }

            ui.add_space(8.0);
            ui.label(egui::RichText::new("① 칸에 찍을 것 고르기").strong());
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.tool, Tool::Start, "시작방");
                ui.selectable_value(&mut self.tool, Tool::Boss, "보스방");
                ui.selectable_value(&mut self.tool, Tool::Source, "침식(오염원)");
                ui.selectable_value(&mut self.tool, Tool::Wall, "막힌 칸");
                ui.selectable_value(&mut self.tool, Tool::Erase, "지우기");
            });
            ui.label(
                egui::RichText::new("② 오른쪽 지도의 칸을 클릭\n   (침식·막힌 칸은 다시 클릭하면 취소,\n    마우스 오른쪽 클릭 = 지우기)")
                    .small()
                    .weak(),
            );

            ui.add_space(8.0);
            ui.separator();
            ui.label(egui::RichText::new("침식 위치").strong());
            let before = self.random_mode;
            ui.radio_value(&mut self.random_mode, false, "위치를 앎 (지도에 찍은 칸 사용)");
            ui.radio_value(&mut self.random_mode, true, "위치를 모름 (개수만 알고 무작위)");
            if before != self.random_mode {
                self.changed();
            }
            if self.random_mode {
                ui.indent("rand", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("침식 개수");
                        if ui.add(egui::DragValue::new(&mut self.random_k).range(1..=50)).changed() {
                            self.changed();
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("시뮬레이션 횟수");
                        if ui
                            .add(egui::DragValue::new(&mut self.samples).range(100..=50_000).speed(100))
                            .changed()
                        {
                            self.changed();
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.fix_seed, "씨앗값 고정");
                        ui.add_enabled(self.fix_seed, egui::DragValue::new(&mut self.seed));
                    });
                    ui.label(
                        egui::RichText::new("씨앗값을 고정하면 매번 같은 무작위 결과가 나옵니다.\n지도에 찍은 침식 칸은 이 모드에서 무시됩니다.")
                            .small()
                            .weak(),
                    );
                });
            }

            ui.add_space(8.0);
            ui.separator();
            ui.label(egui::RichText::new("규칙 옵션").strong());
            if ui.checkbox(&mut self.diag, "침식이 대각선으로도 퍼짐").changed() {
                self.changed();
            }
            ui.horizontal(|ui| {
                ui.label("침식 지연(턴)");
                if ui.add(egui::DragValue::new(&mut self.delay).range(0..=10)).changed() {
                    self.changed();
                }
            });
            ui.label(
                egui::RichText::new("지연 1 = 침식이 퍼지는 그 턴에 들어가도\n깨끗한 것으로 인정")
                    .small()
                    .weak(),
            );
            ui.checkbox(&mut self.b_up, "B가 커질수록 위쪽으로 표시");

            ui.add_space(12.0);
            let btn = egui::Button::new(egui::RichText::new("계산하기").size(20.0).strong())
                .min_size(vec2(ui.available_width(), 40.0));
            if ui.add(btn).clicked() {
                let ctx = ui.ctx().clone();
                self.start_compute(&ctx);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("예시 지도").clicked() {
                    self.load_example();
                }
                if ui.button("침식·막힘 모두 지우기").clicked() {
                    self.sources.clear();
                    self.walls.clear();
                    self.changed();
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.label(egui::RichText::new("지도 파일").strong());
            ui.add(egui::TextEdit::singleline(&mut self.file_path).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                if ui.button("불러오기").clicked() {
                    let p = std::path::PathBuf::from(&self.file_path);
                    self.load_file(&p);
                }
                if ui.button("저장").clicked() {
                    self.save_file();
                }
            });
            ui.label(
                egui::RichText::new("지도 .txt 파일을 이 창에 끌어다 놓아도 불러옵니다.").small().weak(),
            );
        });
        if running {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("계산 중...");
            });
        }
    }

    // ───────────── 가운데: 격자 지도 ─────────────
    fn grid_ui(&mut self, ui: &mut egui::Ui) {
        let (w, h) = (self.w, self.h);
        let label = 26.0;
        let avail = ui.available_size() - vec2(0.0, 70.0);
        let cell = ((avail.x - label) / w as f32).min((avail.y - label) / h as f32).clamp(22.0, 90.0);
        let (resp, painter) =
            ui.allocate_painter(vec2(label + cell * w as f32, label + cell * h as f32), Sense::click());
        let origin = resp.rect.min + vec2(label, label);
        let row_of = |b: usize| if self.b_up { h - 1 - b } else { b };
        let cell_rect = |a: usize, b: usize| {
            Rect::from_min_size(
                origin + vec2(a as f32 * cell, row_of(b) as f32 * cell),
                vec2(cell, cell),
            )
        };
        let text_col = ui.visuals().text_color();

        // 좌표 눈금
        for a in 0..w {
            painter.text(
                Pos2::new(origin.x + (a as f32 + 0.5) * cell, resp.rect.min.y + label * 0.5),
                Align2::CENTER_CENTER,
                a.to_string(),
                FontId::proportional(13.0),
                text_col,
            );
        }
        for b in 0..h {
            painter.text(
                Pos2::new(resp.rect.min.x + label * 0.45, origin.y + (row_of(b) as f32 + 0.5) * cell),
                Align2::CENTER_CENTER,
                b.to_string(),
                FontId::proportional(13.0),
                text_col,
            );
        }
        painter.text(resp.rect.min, Align2::LEFT_TOP, "B\\A", FontId::proportional(10.0), text_col);

        // 미리보기용 오염 턴 (위치를 알 때)
        let preview: Option<Vec<u32>> = if !self.random_mode && !self.sources.is_empty() {
            Grid::build(&self.config()).ok().map(|g| {
                let src: Vec<usize> = self.sources.iter().map(|&(a, b)| g.idx(a, b)).collect();
                g.contam_times(&src, self.delay)
            })
        } else {
            None
        };

        // 결과 정보
        let mut order = vec![None; w * h];
        let mut prob = vec![0.0f64; w * h];
        if let Some(r) = &self.result {
            for s in &r.steps {
                order[s.cell] = Some(s.turn);
                prob[s.cell] = s.clean_prob;
            }
        }

        let base = Color32::from_rgb(52, 56, 66);
        let clean_c = Color32::from_rgb(40, 140, 85);
        let dirty_c = Color32::from_rgb(105, 50, 115);
        let yellow = Color32::from_rgb(255, 205, 0);

        for b in 0..h {
            for a in 0..w {
                let v = b * w + a;
                let r = cell_rect(a, b).shrink(1.5);
                let p = (a, b);
                let is_wall = self.walls.contains(&p);
                let is_src = !self.random_mode && self.sources.contains(&p);
                let fill = if is_wall {
                    Color32::from_rgb(15, 15, 18)
                } else if let Some(_t) = order[v] {
                    lerp_color(dirty_c, clean_c, prob[v] as f32)
                } else {
                    base
                };
                painter.rect_filled(r, 4.0, fill);
                if is_wall {
                    painter.text(r.center(), Align2::CENTER_CENTER, "벽", FontId::proportional(cell * 0.28), Color32::GRAY);
                    continue;
                }

                // 테두리: 시작=하늘색, 보스=빨강, 침식=노랑
                let (border, tag) = if p == self.start {
                    (Some(Color32::from_rgb(80, 200, 255)), "시작")
                } else if p == self.boss {
                    (Some(Color32::from_rgb(255, 80, 80)), "보스")
                } else if is_src {
                    (Some(yellow), "침식")
                } else {
                    (None, "")
                };
                if let Some(c) = border {
                    painter.rect_stroke(r, 4.0, Stroke::new((cell * 0.08).max(2.0), c), StrokeKind::Inside);
                    painter.text(
                        r.left_top() + vec2(cell * 0.1, cell * 0.06),
                        Align2::LEFT_TOP,
                        tag,
                        FontId::proportional(cell * 0.2),
                        c,
                    );
                }

                if let Some(t) = order[v] {
                    painter.text(
                        r.center() + vec2(0.0, cell * 0.04),
                        Align2::CENTER_CENTER,
                        t.to_string(),
                        FontId::proportional(cell * 0.36),
                        Color32::WHITE,
                    );
                }
                // 오염 턴 표시 (아래쪽 작은 글씨)
                let contam = self
                    .result
                    .as_ref()
                    .filter(|r| r.known_mode)
                    .map(|r| r.contam[v])
                    .or_else(|| preview.as_ref().map(|c| c[v]));
                if let Some(c) = contam {
                    let s = if c == NEVER { "오염 없음".to_string() } else { format!("{c}턴 오염") };
                    painter.text(
                        r.center_bottom() - vec2(0.0, cell * 0.05),
                        Align2::CENTER_BOTTOM,
                        s,
                        FontId::proportional(cell * 0.17),
                        Color32::from_gray(200),
                    );
                } else if let Some(t) = order[v] {
                    if self.result.as_ref().is_some_and(|r| !r.known_mode) && t > 0 && prob[v] >= 0.0005 {
                        painter.text(
                            r.center_bottom() - vec2(0.0, cell * 0.05),
                            Align2::CENTER_BOTTOM,
                            format!("{:.0}%", prob[v] * 100.0),
                            FontId::proportional(cell * 0.17),
                            Color32::from_gray(210),
                        );
                    }
                }
            }
        }

        // 경로 선
        if let Some(rep) = &self.result {
            let pts: Vec<Pos2> = rep
                .steps
                .iter()
                .map(|s| {
                    let (a, b) = rep.grid.ab(s.cell);
                    cell_rect(a, b).center()
                })
                .collect();
            for (i, seg) in pts.windows(2).enumerate() {
                let strong = rep.steps[i + 1].clean_prob > 0.5;
                let col = if strong {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 200)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 70)
                };
                let d = seg[1] - seg[0];
                let a0 = seg[0] + d * 0.28;
                let a1 = seg[0] + d * 0.72;
                painter.line_segment([a0, a1], Stroke::new(if strong { 3.0 } else { 1.5 }, col));
                // 화살촉
                let dir = d.normalized();
                let n = vec2(-dir.y, dir.x);
                let tip = a1;
                let sz = (cell * 0.08).max(4.0);
                painter.line_segment([tip, tip - dir * sz + n * sz * 0.7], Stroke::new(2.0, col));
                painter.line_segment([tip, tip - dir * sz - n * sz * 0.7], Stroke::new(2.0, col));
            }
        }

        // 클릭 처리
        let to_cell = |pos: Pos2| -> Option<(usize, usize)> {
            let rel = pos - origin;
            if rel.x < 0.0 || rel.y < 0.0 {
                return None;
            }
            let a = (rel.x / cell) as usize;
            let r = (rel.y / cell) as usize;
            if a >= w || r >= h {
                return None;
            }
            let b = if self.b_up { h - 1 - r } else { r };
            Some((a, b))
        };
        self.hover = resp.hover_pos().and_then(to_cell);
        if self.running.is_none() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if let Some(p) = to_cell(pos) {
                    if resp.clicked() {
                        self.apply_tool(self.tool, p);
                    } else if resp.secondary_clicked() {
                        self.apply_tool(Tool::Erase, p);
                    }
                }
            }
        }

        // 범례
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            legend(ui, Color32::from_rgb(80, 200, 255), true, "시작방");
            legend(ui, Color32::from_rgb(255, 80, 80), true, "보스방");
            legend(ui, yellow, true, "침식(오염원)");
            legend(ui, Color32::from_rgb(15, 15, 18), false, "막힌 칸");
            legend(ui, clean_c, false, "깨끗하게 도착");
            legend(ui, dirty_c, false, "오염된 뒤 도착");
        });
        let hover = match self.hover {
            Some((a, b)) => format!("마우스 위치: ({a},{b})"),
            None => "칸 안의 큰 숫자 = 몇 턴째에 도착하는지, 아래 작은 글씨 = 그 칸이 오염되는 턴".into(),
        };
        ui.label(egui::RichText::new(hover).weak());
    }

    // ───────────── 오른쪽: 결과 ─────────────
    fn result_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("계산 결과");
        ui.add_space(4.0);
        if let Some(e) = &self.error {
            ui.colored_label(Color32::from_rgb(255, 120, 120), e);
            return;
        }
        let Some(rep) = &self.result else {
            if self.running.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("계산 중...");
                });
            } else {
                ui.label("왼쪽에서 지도를 정한 뒤 [계산하기] 를 누르세요.");
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "규칙: 0턴에 시작방에 있고 1칸 이동 = 1턴.\n\
                         침식은 매 턴 1칸씩 퍼집니다.\n\
                         '도착 턴 < 그 방이 오염되는 턴' 이면 깨끗하게 도착.\n\
                         모든 방을 한 번씩 지나 보스방에서 끝나는 경로 중\n\
                         깨끗하게 지나는 방이 가장 많은 경로를 찾습니다.",
                    )
                    .weak(),
                );
            }
            return;
        };
        let g = &rep.grid;

        if rep.known_mode {
            let total = rep.clean_total().round() as usize;
            ui.label(
                egui::RichText::new(format!(
                    "오염 전에 들어간 방: {total}칸\n(시작방 제외 {}칸)",
                    total.saturating_sub(1)
                ))
                .size(18.0)
                .strong(),
            );
            if rep.proven_optimal && !rep.truncated {
                ui.colored_label(Color32::from_rgb(120, 220, 140), "이 지도·규칙에서 최댓값입니다 (모든 경우 비교)");
            } else {
                ui.colored_label(Color32::from_rgb(255, 200, 100), "계산량 제한으로 최댓값이라고 단정할 수 없음");
            }
        } else {
            let mut counts = rep.sample_counts.clone();
            counts.sort();
            let n = counts.len();
            let mean = counts.iter().sum::<usize>() as f64 / n as f64;
            ui.label(egui::RichText::new(format!("평균 {mean:.2}칸 깨끗하게 통과")).size(18.0).strong());
            ui.label(format!(
                "{}번 시뮬레이션 (씨앗값 {}) | 최소 {} · 중간 {} · 최대 {}",
                n,
                self.result_seed.unwrap_or(0),
                counts[0],
                counts[n / 2],
                counts[n - 1]
            ));
            // 분포 막대
            let maxc = counts[n - 1];
            let mut freq = vec![0usize; maxc + 1];
            for &c in &counts {
                freq[c] += 1;
            }
            let top = *freq.iter().max().unwrap_or(&1) as f32;
            let (resp, painter) = ui.allocate_painter(vec2(ui.available_width(), 70.0), Sense::hover());
            let r = resp.rect;
            let bw = r.width() / (maxc + 1) as f32;
            for (k, &f) in freq.iter().enumerate() {
                let hgt = (f as f32 / top) * (r.height() - 16.0);
                let x = r.left() + k as f32 * bw;
                let bar = Rect::from_min_max(Pos2::new(x + 1.0, r.bottom() - 14.0 - hgt), Pos2::new(x + bw - 1.0, r.bottom() - 14.0));
                painter.rect_filled(bar, 2.0, Color32::from_rgb(70, 140, 210));
                if bw > 14.0 || k % 2 == 0 {
                    painter.text(
                        Pos2::new(x + bw / 2.0, r.bottom()),
                        Align2::CENTER_BOTTOM,
                        k.to_string(),
                        FontId::proportional(11.0),
                        ui.visuals().text_color(),
                    );
                }
            }
            ui.label(egui::RichText::new("막대 = 깨끗하게 지난 방 수별 비율 (가로축: 칸 수)").small().weak());
            if !(rep.proven_optimal && !rep.truncated) {
                ui.colored_label(Color32::from_rgb(255, 200, 100), "계산량 제한으로 최고라고 단정할 수 없음");
            }
        }
        ui.label(egui::RichText::new(format!("계산 시간 {:.2}초", rep.elapsed_secs)).small().weak());

        ui.horizontal(|ui| {
            if ui.button("결과를 텍스트로 복사").clicked() {
                let text = report_text(rep, self.b_up);
                ui.ctx().copy_text(text);
                self.status = "결과를 클립보드에 복사했습니다 (메모장 등에 붙여넣기)".into();
            }
        });
        ui.separator();

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("steps").striped(true).num_columns(6).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
                ui.strong("턴");
                ui.strong("이동");
                ui.strong("도착 방");
                if rep.known_mode {
                    ui.strong("오염 턴");
                    ui.strong("상태");
                    ui.strong("누적");
                } else {
                    ui.strong("깨끗할 확률");
                    ui.strong("");
                    ui.strong("기대 누적");
                }
                ui.end_row();
                for (i, s) in rep.steps.iter().enumerate() {
                    let mv = if i == 0 { "출발" } else { g.dir_name(rep.steps[i - 1].cell, s.cell, self.b_up) };
                    let mut room = g.fmt_ab(s.cell);
                    if s.cell == g.boss {
                        room += " 보스";
                    }
                    ui.label(s.turn.to_string());
                    ui.label(mv);
                    ui.label(room);
                    if rep.known_mode {
                        let c = rep.contam[s.cell];
                        ui.label(if c == NEVER { "없음".into() } else { format!("{c}턴") });
                        if s.clean_prob > 0.5 {
                            ui.colored_label(Color32::from_rgb(120, 220, 140), "깨끗");
                        } else {
                            ui.colored_label(Color32::from_rgb(200, 140, 220), "오염");
                        }
                        ui.label(format!("{}", s.cum.round() as usize));
                    } else {
                        ui.label(format!("{:.1}%", s.clean_prob * 100.0));
                        ui.label("");
                        ui.label(format!("{:.2}", s.cum));
                    }
                    ui.end_row();
                }
            });
        });
    }
}

fn legend(ui: &mut egui::Ui, c: Color32, border: bool, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    let p = ui.painter();
    if border {
        p.rect_filled(r, 3.0, Color32::from_rgb(52, 56, 66));
        p.rect_stroke(r, 3.0, Stroke::new(3.0, c), StrokeKind::Inside);
    } else {
        p.rect_filled(r, 3.0, c);
    }
    ui.label(text);
    ui.add_space(8.0);
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// 클립보드 복사용 결과 텍스트
fn report_text(rep: &Report, b_up: bool) -> String {
    let g = &rep.grid;
    let mut s = String::new();
    s += &format!(
        "악몽침식 경로 계산 결과 (지도 {}×{}, 시작 {}, 보스 {})\n",
        g.w,
        g.h,
        g.fmt_ab(g.start),
        g.fmt_ab(g.boss)
    );
    if rep.known_mode {
        let total = rep.clean_total().round() as usize;
        s += &format!("오염 전에 들어간 방: {total}칸 (시작방 포함) / {}칸 (시작방 제외)\n", total.saturating_sub(1));
        s += "턴\t이동\t도착 방\t오염 턴\t상태\n";
    } else {
        let n = rep.sample_counts.len();
        let mean = rep.sample_counts.iter().sum::<usize>() as f64 / n as f64;
        s += &format!("평균 {mean:.2}칸 ({n}회 시뮬레이션)\n");
        s += "턴\t이동\t도착 방\t깨끗할 확률\n";
    }
    for (i, st) in rep.steps.iter().enumerate() {
        let mv = if i == 0 { "출발" } else { g.dir_name(rep.steps[i - 1].cell, st.cell, b_up) };
        if rep.known_mode {
            let c = rep.contam[st.cell];
            s += &format!(
                "{}\t{}\t{}\t{}\t{}\n",
                st.turn,
                mv,
                g.fmt_ab(st.cell),
                if c == NEVER { "없음".into() } else { format!("{c}턴") },
                if st.clean_prob > 0.5 { "깨끗" } else { "오염" }
            );
        } else {
            s += &format!("{}\t{}\t{}\t{:.1}%\n", st.turn, mv, g.fmt_ab(st.cell), st.clean_prob * 100.0);
        }
    }
    s
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // 계산 결과 도착 확인
        if let Some(rx) = &self.running {
            match rx.try_recv() {
                Ok(Ok(rep)) => {
                    self.status = format!("계산 완료 ({:.2}초)", rep.elapsed_secs);
                    self.result = Some(rep);
                    self.running = None;
                }
                Ok(Err(e)) => {
                    self.error = Some(e);
                    self.status = "계산 실패".into();
                    self.running = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("계산 중 알 수 없는 오류가 발생했습니다".into());
                    self.running = None;
                }
            }
        }

        // 파일 끌어다 놓기
        let dropped: Vec<std::path::PathBuf> =
            ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if let Some(p) = dropped.first() {
            if self.running.is_none() {
                self.load_file(p);
            }
        }

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(if self.status.is_empty() { "준비" } else { &self.status });
            });
        });
        egui::Panel::left("settings").resizable(false).exact_size(290.0).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                self.settings_ui(ui);
            });
        });
        egui::Panel::right("result").resizable(true).default_size(430.0).min_size(320.0).show(ui, |ui| {
            self.result_ui(ui);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            self.grid_ui(ui);
        });
    }
}

/// 한글 글꼴 불러오기 (Windows: 맑은 고딕)
fn setup_fonts(ctx: &egui::Context) {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let candidates = [
        format!(r"{windir}\Fonts\malgun.ttf"),
        format!(r"{windir}\Fonts\gulim.ttc"),
        "/System/Library/Fonts/AppleSDGothicNeo.ttc".into(),
        "/usr/share/fonts/truetype/nanum/NanumGothic.ttf".into(),
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc".into(),
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc".into(),
    ];
    for p in candidates {
        if let Ok(bytes) = std::fs::read(&p) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("korean".into(), Arc::new(egui::FontData::from_owned(bytes)));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "korean".into());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().push("korean".into());
            ctx.set_fonts(fonts);
            return;
        }
    }
}

fn main() {
    if let Err(e) = run_app() {
        // 창이 아예 뜨지 않으면 화면에 알릴 방법이 없으므로 exe 옆에 기록을 남긴다
        let path = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("game_path_calc_gui_오류.txt")))
            .unwrap_or_else(|| "game_path_calc_gui_오류.txt".into());
        let msg = format!(
            "창을 여는 데 실패했습니다.\n원인: {e}\n\n\
             그래픽 드라이버가 OpenGL 2.0 이상을 지원해야 합니다.\n\
             원격 데스크톱이나 가상 PC에서는 실패할 수 있습니다.\n\
             이 경우 명령줄 버전(game_path_calc.exe)을 사용하세요.\n"
        );
        let _ = std::fs::write(path, msg);
        std::process::exit(1);
    }
}

fn run_app() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("악몽침식 경로 계산기")
            .with_inner_size([1320.0, 840.0])
            .with_min_inner_size([900.0, 600.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "악몽침식 경로 계산기",
        options,
        Box::new(|cc| {
            setup_fonts(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(App::new()))
        }),
    )
}
