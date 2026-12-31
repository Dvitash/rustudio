//! Scenario files: one TOML file per named scenario under a `scenarios/`
//! folder (`scenarios/shop/insufficient-currency.toml` is
//! `shop/insufficient-currency`), and how they compose.
//!
//! Composition: `extends = ["base/one-player", "shop/open"]` merges each
//! parent (itself fully resolved) in order, then the file itself: a value
//! set later wins, `args` tables merge key by key, and lists (`step`,
//! `input`, `camera`, `probe`, `capture`, `expect`, `tags`) concatenate.
//! `before = ["tutorial/first-visit"]` plays those scenarios first, as
//! earlier sessions of the same game sharing its saved data (DataStores),
//! then this one.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as J};

/// The clocks a phase runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Timing {
    /// `--fixed-dt`: simulated time, frames as fast as the machine allows;
    /// two runs of an unchanged scenario give the same records.
    Fixed,
    /// The wall clock: for behaviour that depends on real time or on the
    /// device's performance (frame budgets, timeouts against real time).
    Realtime,
}

/// One scenario file as written.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Def {
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Only for composition (`extends`): never run on its own or by a pattern.
    #[serde(rename = "abstract")]
    pub is_abstract: Option<bool>,
    #[serde(default)]
    pub extends: Vec<String>,
    #[serde(default)]
    pub before: Vec<String>,
    /// A .rbxl / .rbxlx, a Rojo *.project.json (or its folder) or a
    /// *.carbon.json, relative to this file. Default: the game the
    /// `scenarios/` folder belongs to.
    pub place: Option<String>,
    /// Simulated players (1..=8).
    pub clients: Option<u8>,
    /// When the session ends (seconds of Play), unless `Scenario.done()` ends it first.
    pub seconds: Option<f64>,
    pub timing: Option<Timing>,
    /// The fixed step (`1/60`, `0.0166`, `60hz`); default 1/60.
    pub fixed_dt: Option<String>,
    pub seed: Option<u64>,
    /// tick / os.time / DateTime.now at Play start (Unix seconds).
    pub epoch: Option<f64>,
    pub rtt_ms: Option<f64>,
    /// `WxH` of the view clicks and pictures use; default 1280x720.
    pub window: Option<String>,
    /// A Device Simulator device id (`iphone_14`) to play on. Input positions
    /// are then its screen's points; `touch` inputs need a phone or tablet.
    pub device: Option<String>,
    /// Draw frames (GPU, headless) so captures write pictures; default off:
    /// CPU only, no renderer.
    pub render: Option<bool>,
    /// Record a profiler capture of the session and report its frames.
    pub profile: Option<bool>,
    /// Wall-clock limit for one session (seconds).
    pub timeout: Option<f64>,
    /// Error lines in the Output don't fail the scenario.
    pub allow_errors: Option<bool>,
    /// This scenario reproduces a known bug: it is expected to fail until
    /// the fix lands (then it reports an unexpected pass).
    pub known_failure: Option<String>,
    /// Initial state: `StudioTestService:GetTestArgs()` and `Scenario.args`.
    #[serde(default)]
    pub args: Map<String, J>,
    #[serde(default)]
    pub step: Vec<Step>,
    #[serde(default)]
    pub input: Vec<Input>,
    #[serde(default)]
    pub camera: Vec<Camera>,
    #[serde(default)]
    pub probe: Vec<Probe>,
    #[serde(default)]
    pub capture: Vec<Capture>,
    #[serde(default)]
    pub expect: Vec<Expect>,
}

/// Luau run on one side of Play at a time.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub name: Option<String>,
    #[serde(default)]
    pub at: f64,
    /// `server`, `client` (client 1), `client:N` or `clients` (every client).
    #[serde(default = "server")]
    pub side: String,
    pub code: Option<String>,
    /// A .luau file, relative to the scenario file.
    pub file: Option<String>,
}

fn server() -> String {
    "server".into()
}

/// Real input, delivered to client 1's window as a person's would be.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub name: Option<String>,
    #[serde(default)]
    pub at: f64,
    /// An egui key name (`Space`, `B`, `Enter`, `ctrl+Z`).
    pub key: Option<String>,
    /// A gamepad input on Gamepad1: a KeyCode name (`ButtonA`, `DPadUp`) or a
    /// stick direction (`Thumbstick1Up`). The pad is connected from Play's
    /// start, and `key` inputs drive it too.
    pub pad: Option<String>,
    /// With `key`, `pad`, `click` or `touch`: seconds held.
    pub hold: Option<f64>,
    /// View pixels `[x, y]`.
    pub click: Option<[f64; 2]>,
    /// Typed into the focused TextBox.
    pub text: Option<String>,
    #[serde(rename = "move")]
    pub move_to: Option<[f64; 2]>,
    /// Wheel notches (positive: forward).
    pub wheel: Option<f64>,
    pub wheel_at: Option<[f64; 2]>,
    /// Left-drag `[x1, y1, x2, y2]`.
    pub drag: Option<[f64; 4]>,
    /// Right-drag by `[dx, dy]` pixels (turns the camera).
    pub right_drag: Option<[f64; 2]>,
    /// The right button held this many seconds.
    pub right_hold: Option<f64>,
    /// Shift held this many seconds.
    pub shift_hold: Option<f64>,
    /// The window without focus this many seconds.
    pub focus_loss: Option<f64>,
    /// A finger at `[x, y]`, or dragged `[x1, y1, x2, y2]`, down for `hold`
    /// seconds (default 0.1).
    pub touch: Option<Vec<f64>>,
    /// With `touch`: which finger (default 1), to have several down at once.
    pub finger: Option<u64>,
    /// With `touch`: the system takes the finger away instead of it lifting
    /// (it still ends with UserInputState.End, but taps and clicks nothing).
    pub cancel: Option<bool>,
}

/// Camera state set on a client at a time.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Camera {
    #[serde(default)]
    pub at: f64,
    #[serde(default = "one")]
    pub client: u8,
    pub position: Option<[f64; 3]>,
    pub look_at: Option<[f64; 3]>,
    pub fov: Option<f64>,
    /// `scriptable` (default with a position) or `custom` (back to the
    /// game's own camera).
    pub mode: Option<String>,
}

fn one() -> u8 {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProbeKind {
    /// Position, velocity and Humanoid state of targets.
    Physics,
    /// Playing animation tracks of targets (and AnimationPlayed events).
    Animation,
    /// Visible GuiObjects: path, rectangle, text.
    Gui,
    /// Heartbeat frames and their step between samples.
    Timing,
    /// The value a Luau body returns.
    Value,
}

/// Samples taken in the game while it runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub name: Option<String>,
    pub kind: ProbeKind,
    /// `server`, `client` or `client:N`; default client 1 (the server for `value`).
    pub side: Option<String>,
    /// `@character`, `@character:N` (player N, on the server) or an
    /// instance path (`Workspace.Ball`).
    #[serde(default)]
    pub targets: Vec<String>,
    /// Seconds between samples.
    pub every: Option<f64>,
    /// Sample at these times instead.
    #[serde(default)]
    pub at: Vec<f64>,
    #[serde(default)]
    pub from: f64,
    /// `gui`: only paths containing this.
    pub filter: Option<String>,
    pub limit: Option<u32>,
    /// `value`: a Luau body returning the value (`return #game.Players:GetPlayers()`).
    pub code: Option<String>,
}

impl Probe {
    pub fn key(&self) -> String {
        self.name.clone().unwrap_or_else(|| {
            match self.kind {
                ProbeKind::Physics => "physics",
                ProbeKind::Animation => "animation",
                ProbeKind::Gui => "gui",
                ProbeKind::Timing => "timing",
                ProbeKind::Value => "value",
            }
            .to_string()
        })
    }
}

/// A capture: the game's state (GUI, character, focus) recorded at a time,
/// and a picture when the scenario renders.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub name: Option<String>,
    pub at: f64,
    /// State only (no picture) even when rendering.
    #[serde(default)]
    pub state_only: bool,
}

/// One expected result. Exactly one subject (`value`, `check`, `output`,
/// `metric`, `input`) and the comparisons that apply to it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub name: Option<String>,
    /// A recorded value (`Scenario.record(key, v)`), probe or capture name.
    pub value: Option<String>,
    /// A named `Scenario.check` (or `*` for every check) must have passed.
    pub check: Option<String>,
    /// A line of the Output containing this text.
    pub output: Option<String>,
    /// A number or word of the run's result: `errors`, `warnings`,
    /// `ended`, `seconds`, `frames.p99_ms`, `frames.mean_work_ms`,
    /// `frames.max_ms`, `process.peak_rss_mb`, `process.cpu_s`.
    pub metric: Option<String>,
    /// A named input's fate.
    pub input: Option<String>,

    /// Which side recorded the value: `server`, `client1`, `client2`…
    pub side: Option<String>,
    /// A field inside the value (`pos.y`, `@character.state`, `1.name`).
    pub field: Option<String>,
    /// Over the samples: `last` (default), `first`, `max`, `min`, `count`,
    /// `changes`, `any`, `all`.
    pub over: Option<String>,
    /// The latest sample at or before this time.
    pub at: Option<f64>,
    pub from: Option<f64>,
    pub to: Option<f64>,

    pub equals: Option<J>,
    pub not_equals: Option<J>,
    pub at_least: Option<f64>,
    pub at_most: Option<f64>,
    pub near: Option<f64>,
    pub tolerance: Option<f64>,
    pub contains: Option<J>,
    pub exists: Option<bool>,
    /// With `output`: the text must not appear.
    #[serde(default)]
    pub absent: bool,

    /// With `input`: `game` (scripts got it unprocessed), `gui` (a TextBox,
    /// GUI button or menu took it: gameProcessedEvent) or `dropped` (never
    /// reached UserInputService).
    pub outcome: Option<String>,
    /// With `input`: the Humanoid reached this state soon after (`Jumping`).
    pub state: Option<String>,
    /// With `input`: seconds after the input to look for `state` (default 1).
    pub within: Option<f64>,
    /// With `input`: what took it contains this (`PromoCode`).
    pub culprit: Option<String>,
}

impl Expect {
    pub fn subject(&self) -> Result<(&'static str, &str), String> {
        let subjects = [
            ("value", self.value.as_deref()),
            ("check", self.check.as_deref()),
            ("output", self.output.as_deref()),
            ("metric", self.metric.as_deref()),
            ("input", self.input.as_deref()),
        ];
        let set: Vec<(&'static str, &str)> = subjects
            .iter()
            .filter_map(|(k, v)| v.map(|v| (*k, v)))
            .collect();
        match set.as_slice() {
            [one] => Ok(*one),
            [] => Err("an [[expect]] needs one of value, check, output, metric or input".into()),
            _ => Err(format!(
                "an [[expect]] has {} subjects ({}); give it one",
                set.len(),
                set.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(", ")
            )),
        }
    }

    fn has_comparison(&self) -> bool {
        self.equals.is_some()
            || self.not_equals.is_some()
            || self.at_least.is_some()
            || self.at_most.is_some()
            || self.near.is_some()
            || self.contains.is_some()
            || self.exists.is_some()
    }

    pub fn validate(&self) -> Result<(), String> {
        let (kind, _) = self.subject()?;
        match kind {
            "value" | "metric" if !self.has_comparison() => Err(format!(
                "[[expect]] {kind}: add equals, not_equals, at_least, at_most, near, contains or exists"
            )),
            "input" if self.outcome.is_none() && self.state.is_none() && self.culprit.is_none() => {
                Err("[[expect]] input: add outcome, state or culprit".into())
            }
            _ => {
                if let Some(o) = self.over.as_deref() {
                    if !matches!(
                        o,
                        "last" | "first" | "max" | "min" | "count" | "changes" | "any" | "all"
                    ) {
                        return Err(format!(
                            "[[expect]] over = {o:?}: last, first, max, min, count, changes, any or all"
                        ));
                    }
                }
                if let Some(o) = self.outcome.as_deref() {
                    if !matches!(o, "game" | "gui" | "dropped") {
                        return Err(format!("[[expect]] outcome = {o:?}: game, gui or dropped"));
                    }
                }
                Ok(())
            }
        }
    }
}

impl Input {
    /// The input as rustudio harness flags (times in seconds of Play).
    pub fn flags(&self) -> Result<Vec<String>, String> {
        let at = self.at;
        let xy = |p: [f64; 2]| format!("{},{}", p[0], p[1]);
        let mut actions: Vec<Vec<String>> = Vec::new();
        if let Some(k) = &self.key {
            let v = match self.hold {
                Some(h) => format!("{k}@{at}:{h}"),
                None => format!("{k}@{at}"),
            };
            actions.push(vec!["--key".into(), v]);
        }
        if let Some(p) = &self.pad {
            let v = match self.hold {
                Some(h) => format!("{p}@{at}:{h}"),
                None => format!("{p}@{at}"),
            };
            if rustudio_player::run_harness::HarnessAction::parse_pad(&v).is_none() {
                return Err(format!(
                    "input {}: unknown gamepad input {p:?} (ButtonA, DPadUp, ButtonR2, Thumbstick1Up…)",
                    self.label()
                ));
            }
            actions.push(vec!["--pad".into(), v]);
        }
        if let Some(p) = self.click {
            actions.push(match self.hold {
                Some(h) => vec!["--lhold".into(), format!("{}@{at}:{h}", xy(p))],
                None => vec!["--click".into(), format!("{}@{at}", xy(p))],
            });
        }
        if let Some(t) = &self.text {
            actions.push(vec!["--type".into(), format!("{t}@{at}")]);
        }
        if let Some(p) = self.move_to {
            actions.push(vec!["--move".into(), format!("{}@{at}", xy(p))]);
        }
        if let Some(n) = self.wheel {
            actions.push(vec![
                "--wheel".into(),
                match self.wheel_at {
                    Some(p) => format!("{n}@{at}:{}", xy(p)),
                    None => format!("{n}@{at}"),
                },
            ]);
        }
        if let Some([x1, y1, x2, y2]) = self.drag {
            actions.push(vec!["--ldrag".into(), format!("{x1},{y1}>{x2},{y2}@{at}")]);
        }
        if let Some(d) = self.right_drag {
            actions.push(vec!["--rdrag".into(), format!("{}@{at}", xy(d))]);
        }
        if let Some(h) = self.right_hold {
            actions.push(vec!["--rhold".into(), format!("{at}:{h}")]);
        }
        if let Some(h) = self.shift_hold {
            actions.push(vec!["--shift".into(), format!("{at}:{h}")]);
        }
        if let Some(h) = self.focus_loss {
            let v = format!("{at}:{h}");
            if rustudio_player::run_harness::HarnessAction::parse_focus_loss(&v).is_none() {
                return Err(format!(
                    "input {}: focus_loss = {h}: seconds above 0, from an at of 0 or later",
                    self.label()
                ));
            }
            actions.push(vec!["--focus-loss".into(), v]);
        }
        if let Some(p) = &self.touch {
            let path = match p[..] {
                [x, y] => format!("{x},{y}"),
                [x1, y1, x2, y2] => format!("{x1},{y1}>{x2},{y2}"),
                _ => {
                    return Err(format!(
                        "input {}: touch is [x, y] or [x1, y1, x2, y2]",
                        self.label()
                    ));
                }
            };
            let v = format!(
                "{}:{path}@{at}:{}{}",
                self.finger.unwrap_or(1),
                self.hold.unwrap_or(0.1),
                if self.cancel == Some(true) { ":cancel" } else { "" }
            );
            if rustudio_player::run_harness::HarnessAction::parse_touch(&v).is_none() {
                return Err(format!(
                    "input {}: touch needs a hold above 0 and an at of 0 or later",
                    self.label()
                ));
            }
            actions.push(vec!["--touch".into(), v]);
        } else if self.finger.is_some() || self.cancel.is_some() {
            return Err(format!(
                "input {}: finger and cancel go with touch",
                self.label()
            ));
        }
        if self.hold.is_some() && self.key.is_none() && self.pad.is_none() && self.click.is_none() && self.touch.is_none() {
            return Err(format!(
                "input {}: hold goes with key, pad, click or touch",
                self.label()
            ));
        }
        if self.wheel_at.is_some() && self.wheel.is_none() {
            return Err(format!("input {}: wheel_at goes with wheel", self.label()));
        }
        if let Some(k) = &self.key {
            if rustudio_player::run_harness::parse_harness_key(k).is_none() {
                return Err(format!(
                    "input {}: unknown key {k:?} (egui key names: Space, A, Enter, Escape, ctrl+Z…)",
                    self.label()
                ));
            }
        }
        if !(at.is_finite() && at >= 0.0) {
            return Err(format!(
                "input {}: at must be a time in seconds",
                self.label()
            ));
        }
        match actions.len() {
            1 => Ok(actions.pop().unwrap()),
            0 => Err(format!(
                "input {}: give one of key, pad, click, text, move, wheel, drag, right_drag, right_hold, shift_hold, focus_loss, touch",
                self.label()
            )),
            _ => Err(format!("input {}: one action per [[input]]", self.label())),
        }
    }

    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| format!("@{}", self.at))
    }

    /// What UserInputService should see for this input: (UserInputType
    /// name, KeyCode name), for inputs the diagnostics follow.
    pub fn observed(&self) -> Option<(&'static str, Option<String>)> {
        if let Some(k) = &self.key {
            let (key, _) = rustudio_player::run_harness::parse_harness_key(k)?;
            let name = rustudio_player::play::key_name(key, true).unwrap_or_else(|| key.name());
            return Some(("Keyboard", Some(name.to_string())));
        }
        if let Some(p) = &self.pad {
            // (a stick sends InputChanged only, connect and disconnect none)
            return (p.starts_with("Button") || p.starts_with("DPad")).then(|| ("Gamepad1", Some(p.clone())));
        }
        if self.click.is_some() || self.drag.is_some() {
            return Some(("MouseButton1", None));
        }
        if self.touch.is_some() {
            return Some(("Touch", None));
        }
        if self.right_drag.is_some() || self.right_hold.is_some() {
            return Some(("MouseButton2", None));
        }
        None
    }
}

/// A scenario with its composition resolved.
#[derive(Debug, Clone)]
pub struct Scenario {
    pub name: String,
    pub file: PathBuf,
    pub def: Def,
    /// Earlier sessions (resolved, in order, nested `before`s flattened).
    pub before: Vec<Scenario>,
}

impl Scenario {
    pub fn is_abstract(&self) -> bool {
        self.def.is_abstract.unwrap_or(false)
    }
}

/// The scenario folders to look in, first match wins.
#[derive(Debug, Clone)]
pub struct Library {
    pub roots: Vec<PathBuf>,
}

/// A listed scenario.
#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub name: String,
    pub file: PathBuf,
    pub description: Option<String>,
    pub tags: Vec<String>,
    #[serde(rename = "abstract")]
    pub is_abstract: bool,
}

impl Library {
    /// `dirs` (from --dir), then RUSTUDIO_SCENARIO_PATH (`:`-separated),
    /// then the nearest `scenarios/` folder at or above `cwd`.
    pub fn discover(dirs: &[PathBuf], cwd: &Path) -> Library {
        let mut roots: Vec<PathBuf> = dirs.iter().map(|d| absolute(d, cwd)).collect();
        if let Some(p) = std::env::var_os("RUSTUDIO_SCENARIO_PATH") {
            roots.extend(
                std::env::split_paths(&p)
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|d| absolute(&d, cwd)),
            );
        }
        if roots.is_empty() {
            let mut dir = Some(cwd);
            while let Some(d) = dir {
                let s = d.join("scenarios");
                if s.is_dir() {
                    roots.push(s);
                    break;
                }
                if d.join(".git").exists() {
                    break;
                }
                dir = d.parent();
            }
        }
        Library { roots }
    }

    pub fn entries(&self) -> Vec<Entry> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for root in &self.roots {
            let mut files = Vec::new();
            toml_files(root, &mut files);
            files.sort();
            for f in files {
                let Some(name) = name_of(root, &f) else {
                    continue;
                };
                if !seen.insert(name.clone()) {
                    continue;
                }
                let def = read_def(&f).ok();
                out.push(Entry {
                    name,
                    file: f,
                    description: def.as_ref().and_then(|d| d.description.clone()),
                    tags: def.as_ref().map(|d| d.tags.clone()).unwrap_or_default(),
                    is_abstract: def.as_ref().and_then(|d| d.is_abstract).unwrap_or(false),
                });
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub fn find(&self, name: &str) -> Option<PathBuf> {
        let rel = name.trim_end_matches(".toml");
        self.roots
            .iter()
            .map(|r| r.join(format!("{rel}.toml")))
            .find(|p| p.is_file())
    }

    /// Names matching each pattern: an exact name, a glob (`shop/*`,
    /// `**`), or a tag (`tag:smoke`). Patterns never pick abstract scenarios;
    /// an exact name may.
    pub fn select(&self, patterns: &[String]) -> Result<Vec<String>, String> {
        let entries = self.entries();
        let mut out: Vec<String> = Vec::new();
        for p in patterns {
            let picked: Vec<String> = if let Some(tag) = p.strip_prefix("tag:") {
                entries
                    .iter()
                    .filter(|e| !e.is_abstract && e.tags.iter().any(|t| t == tag))
                    .map(|e| e.name.clone())
                    .collect()
            } else if p.contains(['*', '?', '[']) {
                let pat = glob::Pattern::new(p).map_err(|e| format!("{p}: {e}"))?;
                let opts = glob::MatchOptions {
                    require_literal_separator: !p.contains("**"),
                    ..Default::default()
                };
                entries
                    .iter()
                    .filter(|e| !e.is_abstract && pat.matches_with(&e.name, opts))
                    .map(|e| e.name.clone())
                    .collect()
            } else if self.find(p).is_some() {
                vec![p.trim_end_matches(".toml").to_string()]
            } else {
                Vec::new()
            };
            if picked.is_empty() {
                return Err(self.unknown(p, &entries));
            }
            for n in picked {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
        Ok(out)
    }

    fn unknown(&self, name: &str, entries: &[Entry]) -> String {
        let near: Vec<&str> = entries
            .iter()
            .filter(|e| {
                let last = name.rsplit('/').next().unwrap_or(name);
                e.name.contains(last)
                    || name
                        .split('/')
                        .next()
                        .is_some_and(|d| e.name.starts_with(d))
            })
            .map(|e| e.name.as_str())
            .take(6)
            .collect();
        let roots = if self.roots.is_empty() {
            "no scenarios/ folder found (run inside a game repo, or pass --dir DIR)".to_string()
        } else {
            format!(
                "looked in {}",
                self.roots
                    .iter()
                    .map(|r| r.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        if near.is_empty() {
            format!("no scenario {name:?}; {roots} (`scenario list` shows them)")
        } else {
            format!(
                "no scenario {name:?}; did you mean {}? ({roots})",
                near.join(", ")
            )
        }
    }

    /// The scenario with `extends` merged and `before` resolved.
    pub fn load(&self, name: &str) -> Result<Scenario, String> {
        self.load_inner(name, &mut Vec::new())
    }

    fn load_inner(&self, name: &str, stack: &mut Vec<String>) -> Result<Scenario, String> {
        let name = name.trim_end_matches(".toml").to_string();
        if stack.contains(&name) {
            stack.push(name);
            return Err(format!(
                "scenario composition cycle: {}",
                stack.join(" -> ")
            ));
        }
        let file = self
            .find(&name)
            .ok_or_else(|| self.unknown(&name, &self.entries()))?;
        let own = read_def(&file)?;
        stack.push(name.clone());
        let mut merged = Def::default();
        for parent in &own.extends {
            let p = self
                .load_inner(parent, stack)
                .map_err(|e| format!("{name}: extends {parent}: {e}"))?;
            if !p.before.is_empty() {
                stack.pop();
                return Err(format!(
                    "{name}: extends {parent}, which has `before` sessions; put `before` in {name} itself"
                ));
            }
            merged = merge(merged, p.def);
        }
        let mut before = Vec::new();
        for b in &own.before {
            let s = self
                .load_inner(b, stack)
                .map_err(|e| format!("{name}: before {b}: {e}"))?;
            before.extend(s.before.iter().cloned());
            before.push(Scenario {
                before: Vec::new(),
                ..s
            });
        }
        stack.pop();
        let mut def = merge(merged, own);
        // (a parent's abstractness doesn't pass on)
        def.is_abstract = read_def(&file)?.is_abstract;
        def.extends.clear();
        def.before.clear();
        validate(&name, &def)?;
        Ok(Scenario {
            name,
            file,
            def,
            before,
        })
    }
}

fn absolute(p: &Path, cwd: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    }
}

fn toml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            toml_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "toml") {
            out.push(p);
        }
    }
}

fn name_of(root: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(root).ok()?.with_extension("");
    Some(
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// Reads one file, with its relative paths (place, step files) made absolute.
pub fn read_def(file: &Path) -> Result<Def, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut def: Def = toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let dir = file.parent().unwrap_or(Path::new("."));
    if let Some(p) = &def.place {
        def.place = Some(dir.join(p).to_string_lossy().into_owned());
    }
    for s in &mut def.step {
        if let Some(f) = &s.file {
            s.file = Some(dir.join(f).to_string_lossy().into_owned());
        }
    }
    Ok(def)
}

/// `base` then `top`: top's values win, args merge, lists concatenate.
pub fn merge(base: Def, top: Def) -> Def {
    let mut tags = base.tags;
    for t in top.tags {
        if !tags.contains(&t) {
            tags.push(t);
        }
    }
    let mut args = base.args;
    merge_args(&mut args, top.args);
    fn cat<T>(mut a: Vec<T>, b: Vec<T>) -> Vec<T> {
        a.extend(b);
        a
    }
    Def {
        description: top.description.or(base.description),
        tags,
        is_abstract: top.is_abstract.or(base.is_abstract),
        extends: top.extends,
        before: if top.before.is_empty() {
            base.before
        } else {
            top.before
        },
        place: top.place.or(base.place),
        clients: top.clients.or(base.clients),
        seconds: top.seconds.or(base.seconds),
        timing: top.timing.or(base.timing),
        fixed_dt: top.fixed_dt.or(base.fixed_dt),
        seed: top.seed.or(base.seed),
        epoch: top.epoch.or(base.epoch),
        rtt_ms: top.rtt_ms.or(base.rtt_ms),
        window: top.window.or(base.window),
        device: top.device.or(base.device),
        render: top.render.or(base.render),
        profile: top.profile.or(base.profile),
        timeout: top.timeout.or(base.timeout),
        allow_errors: top.allow_errors.or(base.allow_errors),
        known_failure: top.known_failure.or(base.known_failure),
        args,
        step: cat(base.step, top.step),
        input: cat(base.input, top.input),
        camera: cat(base.camera, top.camera),
        probe: cat(base.probe, top.probe),
        capture: cat(base.capture, top.capture),
        expect: cat(base.expect, top.expect),
    }
}

/// Tables merge key by key; anything else is replaced.
pub fn merge_args(into: &mut Map<String, J>, top: Map<String, J>) {
    for (k, v) in top {
        match (into.get_mut(&k), v) {
            (Some(J::Object(a)), J::Object(b)) => merge_args(a, b),
            (_, v) => {
                into.insert(k, v);
            }
        }
    }
}

/// Checks a resolved definition before anything runs.
pub fn validate(name: &str, d: &Def) -> Result<(), String> {
    let e = |m: String| Err(format!("{name}: {m}"));
    let clients = d.clients.unwrap_or(1);
    if !(1..=8).contains(&clients) {
        return e(format!("clients = {clients}: 1 to 8"));
    }
    if let Some(s) = d.seconds {
        if !(s.is_finite() && s > 0.0) {
            return e(format!("seconds = {s}: a positive number"));
        }
    }
    if let Some(dt) = &d.fixed_dt {
        if rustudio_core::sim_clock::parse_dt(dt).is_none() {
            return e(format!("fixed_dt = {dt:?}: 1/60, 0.0166 or 60hz"));
        }
    }
    if let Some(w) = &d.window {
        if parse_window(w).is_none() {
            return e(format!("window = {w:?}: WxH"));
        }
    }
    let device = match &d.device {
        Some(id) => match rustudio_core::devices::preset(id) {
            Some(device) => Some(device),
            None => return e(format!("device = {id:?}: no such device (rustudio --device lists them)")),
        },
        None => None,
    };
    for s in &d.step {
        side_clients(&s.side, clients)
            .map_err(|m| format!("{name}: step {}: {m}", s.name.as_deref().unwrap_or("?")))?;
        match (&s.code, &s.file) {
            (Some(_), None) | (None, Some(_)) => {}
            _ => {
                return e(format!(
                    "step {}: give code or file",
                    s.name.as_deref().unwrap_or("?")
                ));
            }
        }
    }
    for i in &d.input {
        i.flags().map_err(|m| format!("{name}: {m}"))?;
        if i.touch.is_some() && !device.as_ref().is_some_and(|d| d.flags().touch && !d.flags().mouse) {
            return e(format!("input {}: touch needs device = a phone or tablet (\"iphone_14\")", i.label()));
        }
    }
    for c in &d.camera {
        if c.client == 0 || c.client > clients {
            return e(format!("camera: client {} of {clients}", c.client));
        }
        if c.mode.as_deref().is_none_or(|m| m == "scriptable") && c.position.is_none() {
            return e("camera: a scriptable camera needs position (and look_at)".into());
        }
        if let Some(m) = &c.mode {
            if m != "scriptable" && m != "custom" {
                return e(format!("camera mode = {m:?}: scriptable or custom"));
            }
        }
    }
    let mut probe_names = BTreeSet::new();
    for p in &d.probe {
        if !probe_names.insert(p.key()) {
            return e(format!("two probes named {:?}; give one a name", p.key()));
        }
        if let Some(s) = &p.side {
            side_clients(s, clients).map_err(|m| format!("{name}: probe {}: {m}", p.key()))?;
        }
        if matches!(p.kind, ProbeKind::Physics | ProbeKind::Animation) && p.targets.is_empty() {
            return e(format!(
                "probe {}: add targets (\"@character\" or an instance path)",
                p.key()
            ));
        }
        if p.kind == ProbeKind::Value && p.code.is_none() {
            return e(format!("probe {}: a value probe needs code", p.key()));
        }
        if p.every.is_some_and(|x| !(x > 0.0)) {
            return e(format!("probe {}: every must be positive", p.key()));
        }
    }
    for x in &d.expect {
        x.validate().map_err(|m| format!("{name}: {m}"))?;
        if let Some(i) = &x.input {
            if !d.input.iter().any(|n| n.name.as_deref() == Some(i)) {
                return e(format!(
                    "[[expect]] input {i:?}: no [[input]] with that name"
                ));
            }
        }
    }
    Ok(())
}

/// The client indexes a side names: server → [], client → [1],
/// client:N → [N], clients → 1..=clients.
pub fn side_clients(side: &str, clients: u8) -> Result<Vec<u8>, String> {
    match side {
        "server" => Ok(Vec::new()),
        "client" => Ok(vec![1]),
        "clients" => Ok((1..=clients).collect()),
        s => match s.strip_prefix("client:").and_then(|n| n.parse::<u8>().ok()) {
            Some(n) if n >= 1 && n <= clients => Ok(vec![n]),
            Some(n) => Err(format!(
                "client:{n} but the scenario has {clients} client(s)"
            )),
            None => Err(format!("side {s:?}: server, client, client:N or clients")),
        },
    }
}

pub fn parse_window(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once('x')?;
    let (w, h) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}
