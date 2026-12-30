//! Umbriel 1.1 sends complete snapshots, including geometry during a drag.
//! A scrolling workspace can place a visible tile over the next monitor in
//! layout coordinates, so clip tiles to their own output before tracking them.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;

use crate::log;
use crate::source::{self, Display, Panel, Report, Shared, Window};

pub fn socket() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("UMBRIEL_SOCKET").filter(|s| !s.is_empty()) {
        return Some(path.into());
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok()?;
    if !desktop.split(':').any(|d| d.eq_ignore_ascii_case("umbriel")) {
        return None;
    }
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    let display = std::env::var("WAYLAND_DISPLAY").ok()?;
    Some(runtime.join(format!("umbriel-{display}.sock")))
}

#[derive(Deserialize)]
struct Position {
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
struct Size {
    width: f64,
    height: f64,
}

#[derive(Deserialize)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Deserialize)]
struct Output {
    name: String,
    enabled: bool,
    position: Position,
    logical_size: Size,
    usable_area: Area,
}

impl From<Output> for Display {
    fn from(output: Output) -> Display {
        let work = output.usable_area;
        Display {
            name: output.name,
            x: output.position.x,
            y: output.position.y,
            w: output.logical_size.width,
            h: output.logical_size.height,
            ax: work.x,
            ay: work.y,
            aw: work.width,
            ah: work.height,
        }
    }
}

#[derive(Deserialize)]
struct View {
    id: String,
    app_id: String,
    output: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    visible: bool,
    floating: bool,
    pinned: bool,
    fullscreen: bool,
    maximized: bool,
    active: bool,
    focused: bool,
    parent: String,
}

#[derive(Deserialize)]
struct Layer {
    namespace: String,
    output: String,
    mapped: bool,
    exclusive_zone: f64,
    x: f64,
    y: f64,
    w: f64,
}

// The layer includes transparent shadow padding. Noctalia measures the
// visible bar margins from the output edges, in logical pixels.
fn noctalia_panels(layers: &[Layer], screens: &[Display], config: &str) -> Vec<Panel> {
    layers
        .iter()
        .filter_map(|layer| {
            let name = layer.namespace.strip_prefix("noctalia-bar-")?;
            let screen = screens.iter().find(|s| s.name == layer.output)?;
            if !layer.mapped || layer.exclusive_zone <= 0. || layer.y != screen.y || layer.w < screen.w / 2. {
                return None;
            }
            let section = format!("[bar.{name}]");
            let margin = |key: &str| {
                config.lines().map(str::trim).skip_while(|l| *l != section).skip(1).take_while(|l| !l.starts_with('[')).find_map(|l| {
                    let (k, v) = l.split_once('=')?;
                    if k.trim() != key {
                        return None;
                    }
                    v.split('#').next()?.trim().parse::<f64>().ok()
                })
            };
            let gap = margin("margin_edge").unwrap_or(0.);
            let inset = margin("margin_ends").unwrap_or(layer.x - screen.x).max(layer.x - screen.x);
            let h = layer.exclusive_zone - gap;
            let w = screen.w - 2. * inset;
            if gap <= 0. || h <= 0. || w <= 0. {
                return None;
            }
            Some(Panel { id: format!("{}:{}", layer.namespace, screen.name), x: screen.x + inset, y: screen.y + gap, w, h })
        })
        .collect()
}

fn bar_config() -> String {
    let dir =
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    dir.and_then(|dir| std::fs::read_to_string(dir.join("noctalia/config.toml")).ok()).unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
enum Event {
    Outputs(Vec<Output>),
    Layers(Vec<Layer>),
    Windows(Vec<View>),
    Overview { open: bool, mode: String },
    SessionLock { state: String },
}

#[derive(Default)]
struct State {
    layers: Vec<Layer>,
    config: String,
    screens: Option<Vec<Display>>,
    views: Option<Vec<View>>,
    overview: bool,
    workspace_preview: bool,
    locked: bool,
}

impl State {
    fn apply(&mut self, event: Event) {
        match event {
            Event::Layers(layers) => {
                self.layers = layers;
                self.config = bar_config();
            }
            Event::Outputs(outputs) => self.screens = Some(outputs.into_iter().filter(|o| o.enabled).map(Display::from).collect()),
            Event::Windows(mut views) => {
                // No stacking index in the IPC. Prefer pinned windows, dialogs
                // and the focused float over other windows in the same layer.
                views.sort_by_key(|v| std::cmp::Reverse((v.pinned, v.fullscreen, !v.parent.is_empty(), v.floating, v.active, v.focused)));
                self.views = Some(views);
            }
            Event::Overview { open, mode } => {
                self.overview = open;
                self.workspace_preview = open && mode == "workspaces";
            }
            Event::SessionLock { state } => self.locked = state != "unlocked",
        }
    }

    fn report(&self) -> Option<Report> {
        let screens = self.screens.as_ref()?;
        let mut report = Report { screens: screens.clone(), hidden: self.locked, allow_large_tiles: true, ..Report::default() };
        report.workspace_preview = self.workspace_preview;
        let panels = noctalia_panels(&self.layers, screens, &self.config);
        if self.workspace_preview {
            report.elsewhere.extend(panels.into_iter().map(|p| p.id));
            for display in &mut report.screens {
                (display.ax, display.ay, display.aw, display.ah) = (display.x, display.y, display.w, display.h);
            }
        } else {
            report.panels = panels;
        }
        for v in self.views.as_ref()? {
            if v.id.is_empty() {
                continue;
            }
            // Overview keeps the panel and snowfall visible. Park window drifts
            // until the previews return to their normal desktop geometry.
            if self.overview || !v.visible {
                report.elsewhere.push(v.id.clone());
                continue;
            }
            let Some(screen) = screens.iter().find(|s| s.name == v.output) else {
                report.elsewhere.push(v.id.clone());
                continue;
            };
            let (mut x, mut w) = (v.x, v.w);
            if !v.floating && !v.pinned && v.parent.is_empty() {
                x = x.max(screen.x);
                w = (v.x + v.w).min(screen.x + screen.w) - x;
            }
            if w <= 0.0 || v.h <= 0.0 {
                report.elsewhere.push(v.id.clone());
                continue;
            }
            report.windows.push(Window {
                id: v.id.clone(),
                class: v.app_id.clone(),
                x,
                y: v.y,
                w,
                h: v.h,
                solid: !v.fullscreen,
                full: v.fullscreen,
                above: v.pinned,
                decorated: true,
                maximized: v.maximized,
                radius: None,
            });
        }
        Some(report)
    }
}

fn listen(path: &std::path::Path, shared: &Shared, retry: &mut Option<std::time::Duration>) -> std::io::Result<()> {
    let mut stream = UnixStream::connect(path)?;
    stream.write_all(b"{\"cmd\":\"subscribe\",\"events\":[\"outputs\",\"layers\",\"windows\",\"overview\",\"session_lock\"]}\n")?;
    let mut state = State::default();
    let mut last = None;
    for line in BufReader::new(stream).lines() {
        state.apply(serde_json::from_str(&line?)?);
        if let Some(report) = state.report()
            && last.as_ref() != Some(&report)
        {
            if last.is_none() {
                log!("Umbriel: {} displays, {} visible windows", report.screens.len(), report.windows.len());
                *retry = None;
            }
            shared.publish(report.clone());
            last = Some(report);
        }
    }
    Err(std::io::Error::other("event stream closed"))
}

pub fn start(shared: Arc<Shared>) -> Result<(), String> {
    let path = socket().ok_or("no Umbriel socket")?;
    std::thread::Builder::new()
        .name("umbriel".into())
        .spawn(move || {
            let mut retry = None;
            loop {
                if let Err(error) = listen(&path, &shared, &mut retry) {
                    log!("Umbriel: {error}, reconnecting");
                    shared.publish(Report::default());
                }
                let delay = source::backoff(retry);
                retry = Some(delay);
                std::thread::sleep(delay);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::{self, Area};
    use snowhush_core::{geometry::V2, simulation::SnowSimulation};

    fn snapshot() -> State {
        let mut state = State::default();
        state.apply(
            serde_json::from_str(
                r#"{"event":"windows","data":[
            {"id":"tile","app_id":"editor","output":"left","x":-1908,"y":54,"w":1896,"h":1014,
            "visible":true,"pinned":false,"floating":false,"active":true,"focused":true,"parent":"","maximized":false,"fullscreen":false}
        ]}"#,
            )
            .unwrap(),
        );
        assert!(state.report().is_none());
        state.apply(
            serde_json::from_str(
                r#"{"event":"outputs","data":[
            {"name":"left","enabled":true,"position":{"x":-1920,"y":0},"logical_size":{"width":1920,"height":1080},
            "usable_area":{"x":-1920,"y":42,"width":1920,"height":1038}}
        ]}"#,
            )
            .unwrap(),
        );
        state
    }

    #[test]
    fn top_bar_excludes_shadow() {
        let mut state = snapshot();
        state.config = "[bar.main]\nmargin_edge = 8\nmargin_ends = 80".into();
        state.layers = vec![Layer {
            namespace: "noctalia-bar-main".into(),
            output: "left".into(),
            mapped: true,
            exclusive_zone: 42.,
            x: -1852.,
            y: 0.,
            w: 1784.,
        }];
        let report = state.report().unwrap();
        let shelf = windows::shelf(&report, &report.screens[0]).unwrap();
        assert!(windows::exists(&report, shelf.id));
        state.apply(Event::Overview { open: true, mode: "workspaces".into() });
        assert!(windows::elsewhere(&state.report().unwrap(), shelf.id));
        state.apply(Event::Overview { open: false, mode: "workspaces".into() });
        assert!(windows::exists(&state.report().unwrap(), shelf.id));
        assert_eq!(shelf.rect, Area { x: -1840., y: 8., w: 1760., h: 34. });
        state.layers[0].mapped = false;
        assert!(state.report().unwrap().panels.is_empty());
    }

    #[test]
    fn panel_pass_controls_accumulation() {
        let area = Area { x: 0., y: 0., w: 960., h: 540. };
        let shelf = windows::Shelf { id: 42, rect: Area { x: 0., y: 8., w: 960., h: 34. }, radius: 4. };
        let surfaces = windows::surfaces(&Report::default(), &area, Some(&shelf), "test");
        for pass in [0., 0.5, 1.] {
            let mut sim = SnowSimulation::new(960., 540., 1.);
            sim.accumulates = true;
            sim.shelf = Some(42);
            sim.panel_pass = pass;
            sim.update_windows(&surfaces, 1.0 / 60.0, &Default::default(), &Default::default(), false);
            for _ in 0..1200 {
                sim.step(1.0 / 60.0, V2::new(-1e6, -1e6));
            }
            let mut buffer = vec![0.; sim.column_count()];
            let piles = sim.write_layers(&mut buffer);
            assert_eq!(piles.iter().any(|p| p.origin.y > 500.), pass < 1.);
            if pass > 0. {
                assert!(piles.iter().any(|p| p.origin.y < 10.));
            }
        }
    }

    fn accumulated(report: &Report) -> usize {
        let mut count = 0;
        for screen in &report.screens {
            let area = Area::work(screen);
            let surfaces = windows::surfaces(report, &area, None, &screen.name);
            if surfaces.is_empty() {
                continue;
            }
            let mut sim = SnowSimulation::new(area.w as f32, area.h as f32, 0.5);
            sim.accumulates = true;
            sim.ground_settles = false;
            sim.covers = windows::covers(report, &area);
            sim.update_windows(&surfaces, 1.0 / 60.0, &Default::default(), &Default::default(), false);
            for _ in 0..1200 {
                sim.step(1.0 / 60.0, V2::new(-1e6, -1e6));
            }
            let mut buffer = vec![0.0; sim.column_count()];
            let piles = sim.write_layers(&mut buffer);
            let settled = piles.iter().filter(|pile| pile.origin.y > 0. && pile.top > 0.).count();
            eprintln!("{}: {} surfaces, {} window drifts", screen.name, surfaces.len(), settled);
            count += settled;
        }
        count
    }

    #[test]
    fn snow_settles_in_gap_above_wide_tile() {
        let report = snapshot().report().unwrap();
        assert_eq!(accumulated(&report), 1);
    }

    #[test]
    fn scrolling_and_hidden_windows() {
        let mut state = snapshot();
        state.views.as_mut().unwrap()[0].x = -300.;
        assert_eq!(state.report().unwrap().windows[0].w, 300.);
        state.views.as_mut().unwrap()[0].x = 12.;
        assert_eq!(state.report().unwrap().elsewhere, ["tile"]);
        state.views.as_mut().unwrap()[0].floating = true;
        assert_eq!(state.report().unwrap().windows[0].w, 1896.);
        state.views.as_mut().unwrap()[0].visible = false;
        assert!(state.report().unwrap().windows.is_empty());
    }

    #[test]
    fn overview_keeps_snowfall_and_parks_window_drifts() {
        let mut state = snapshot();
        let desktop = state.report().unwrap();
        state.apply(Event::Overview { open: true, mode: "workspaces".into() });
        let overview = state.report().unwrap();
        assert!(!overview.hidden);
        assert!(overview.workspace_preview);
        assert_eq!(overview.screens[0].ay, overview.screens[0].y);
        assert!(overview.windows.is_empty());
        assert_eq!(overview.elsewhere, ["tile"]);
        state.apply(Event::Overview { open: false, mode: "workspaces".into() });
        assert_eq!(state.report().unwrap(), desktop);
        state.apply(Event::Overview { open: true, mode: "workspaces".into() });
        state.apply(Event::SessionLock { state: "locked".into() });
        assert!(state.report().unwrap().hidden);
    }

    #[test]
    #[ignore = "requires an Umbriel session with an exposed window edge"]
    fn live_windows() {
        let (ping, _source) = calloop::ping::make_ping().unwrap();
        let shared = Arc::new(Shared::new(ping));
        start(shared.clone()).unwrap();
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if let (_, Some(report)) = shared.report()
                && !report.windows.is_empty()
                && !report.hidden
            {
                assert!(accumulated(&report) > 0);
                return;
            }
        }
        panic!("no visible windows received");
    }
}
