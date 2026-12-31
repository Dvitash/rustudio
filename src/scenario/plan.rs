//! A scenario resolved into what runs: its place and one phase per Play
//! session, each with the exact Luau, inputs and settings. A plan is
//! self-contained (Luau sources inline) and is what a replay file stores.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as J};

use super::def::{self, Capture, Expect, Input, Probe, Scenario, Timing};
use super::luau;

pub const PLAN_FORMAT: &str = "rustudio-scenario-plan/1";

pub const DEFAULT_SECONDS: f64 = 10.0;
pub const DEFAULT_DT: &str = "1/60";
pub const DEFAULT_WINDOW: &str = "1280x720";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub format: String,
    pub name: String,
    pub description: Option<String>,
    pub known_failure: Option<String>,
    pub place: PlaceSpec,
    pub phases: Vec<Phase>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct PlaceSpec {
    pub source: PathBuf,
    /// `rbxl`, `rbxlx`, `project` (Rojo) or `carbon`.
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LuauStep {
    pub name: String,
    /// `server` or `client:N`.
    pub side: String,
    pub at: f64,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Phase {
    pub name: String,
    pub timing: Timing,
    pub fixed_dt: Option<String>,
    pub seed: Option<u64>,
    pub epoch: Option<f64>,
    pub rtt_ms: Option<f64>,
    pub clients: u8,
    pub seconds: f64,
    pub window: String,
    pub device: Option<String>,
    pub render: bool,
    pub profile: bool,
    pub timeout_s: f64,
    pub allow_errors: bool,
    pub args: J,
    pub luau: Vec<LuauStep>,
    pub inputs: Vec<Input>,
    pub probes: Vec<Probe>,
    pub captures: Vec<Capture>,
    pub expects: Vec<Expect>,
}

/// What the command line changes in every phase.
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub seed: Option<u64>,
    pub timing: Option<Timing>,
    pub fixed_dt: Option<String>,
    pub render: Option<bool>,
    pub place: Option<PathBuf>,
    pub set: Map<String, J>,
    /// Extra picture captures (seconds), in the last phase.
    pub shots: Vec<f64>,
    pub timeout_s: Option<f64>,
    pub profile: bool,
}

impl Phase {
    pub fn deterministic(&self) -> bool {
        self.timing == Timing::Fixed
    }

    /// Picture times: the captures that want one, and the end (a shot run
    /// ends at its last shot, so the session still runs to `seconds`).
    pub fn shot_times(&self) -> Vec<f64> {
        if !self.render {
            return Vec::new();
        }
        let mut t: Vec<f64> = self
            .captures
            .iter()
            .filter(|c| !c.state_only && c.at < self.seconds)
            .map(|c| c.at)
            .collect();
        if t.is_empty() {
            return t;
        }
        t.push(self.seconds);
        t.sort_by(f64::total_cmp);
        t.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        t
    }

    /// The child rustudio's arguments (after the place file) and environment.
    pub fn command(
        &self,
        dir: &Path,
        datastore: &Path,
    ) -> Result<(Vec<String>, Vec<(String, String)>), String> {
        let mut a: Vec<String> = vec![
            "--no-ui".into(),
            if self.render {
                "--headless"
            } else {
                "--no-render"
            }
            .into(),
            "--window".into(),
            self.window.clone(),
            "--play".into(),
            "--from-play".into(),
            "--no-plugins".into(),
            "--no-addons".into(),
            "--result".into(),
            path_str(&dir.join("result.json")),
            "--log".into(),
            path_str(&dir.join("output.log")),
            "--seconds".into(),
            self.seconds.to_string(),
        ];
        if self.timing == Timing::Fixed {
            a.push("--fixed-dt".into());
            a.push(self.fixed_dt.clone().unwrap_or_else(|| DEFAULT_DT.into()));
        }
        if let Some(s) = self.seed {
            a.push("--seed".into());
            a.push(s.to_string());
        }
        if self.clients > 1 {
            a.push("--clients".into());
            a.push(self.clients.to_string());
        }
        if let Some(d) = &self.device {
            a.push("--device".into());
            a.push(d.clone());
        }
        if let Some(r) = self.rtt_ms {
            a.push("--rtt".into());
            a.push(r.to_string());
        }
        let luau_dir = dir.join("luau");
        std::fs::create_dir_all(&luau_dir).map_err(|e| format!("{}: {e}", luau_dir.display()))?;
        for (i, s) in self.luau.iter().enumerate() {
            let safe: String = s
                .name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let f = luau_dir.join(format!("{i:03}-{}-{safe}.luau", s.side.replace(':', "")));
            std::fs::write(&f, &s.source).map_err(|e| format!("{}: {e}", f.display()))?;
            a.push("--luau".into());
            a.push(s.side.clone());
            a.push(format!("{}@{}", path_str(&f), s.at));
        }
        for i in &self.inputs {
            a.extend(i.flags()?);
        }
        let shots = self.shot_times();
        if !shots.is_empty() {
            a.push("--screenshot".into());
            a.push(path_str(&dir.join("shot.png")));
            a.push("--shots".into());
            a.push(
                shots
                    .iter()
                    .map(|t| t.to_string())
                    .collect::<Vec<_>>()
                    .join(","),
            );
        }
        if self.profile {
            a.push("--profile-capture".into());
            a.push(path_str(&dir.join("profile.rsprof")));
        }
        let mut env = vec![
            ("RUSTUDIO_MCP".to_string(), "0".to_string()),
            ("RUSTUDIO_NO_UPDATE_CHECK".into(), "1".into()),
            ("RUSTUDIO_NO_DIALOG".into(), "1".into()),
            ("RUSTUDIO_NO_PLUGINS".into(), "1".into()),
            ("RUSTUDIO_NO_ADDONS".into(), "1".into()),
            ("RUSTUDIO_LOCAL_DATASTORE".into(), "1".into()),
            ("RUSTUDIO_LOCAL_DATASTORE_DIR".into(), path_str(datastore)),
            ("RUSTUDIO_TEST_ARGS".into(), self.args.to_string()),
        ];
        if self.timing == Timing::Fixed {
            env.push(("RUSTUDIO_DETERMINISTIC".into(), "1".into()));
        }
        if let Some(e) = self.epoch {
            env.push(("RUSTUDIO_EPOCH".into(), e.to_string()));
        }
        Ok((a, env))
    }
}

/// Environment variables a child must not inherit (the plan sets what it needs).
pub const SCRUB_ENV: &[&str] = &[
    "RUSTUDIO_SEED",
    "RUSTUDIO_CLIENTS",
    "RUSTUDIO_RTT_MS",
    "RUSTUDIO_EPOCH",
    "RUSTUDIO_TEST_ARGS",
    "RUSTUDIO_TEST_RESULT",
    "RUSTUDIO_SCRATCH_UNIVERSE",
    "RUSTUDIO_LIVE_DATA",
    "RUSTUDIO_SAVE_PLACE",
    "RUSTUDIO_SHOW_CORE_UI",
    "RUSTUDIO_FRAME_GRID",
    "RUSTUDIO_HEADLESS_HZ",
];

pub fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// The place a scenario plays: its own `place`, else the game the
/// `scenarios/` folder sits in.
pub fn resolve_place(s: &Scenario, roots: &[PathBuf]) -> Result<PlaceSpec, String> {
    let source = match &s.def.place {
        Some(p) => PathBuf::from(p),
        None => {
            let root = roots
                .iter()
                .find(|r| s.file.starts_with(r))
                .and_then(|r| r.parent())
                .or_else(|| s.file.parent())
                .unwrap_or(Path::new("."));
            default_place(root).ok_or_else(|| {
                format!(
                    "{}: no place; set place = \"…\" (a .rbxl, *.project.json or *.carbon.json) or add default.project.json in {}",
                    s.name,
                    root.display()
                )
            })?
        }
    };
    place_spec(&source)
}

pub fn place_spec(source: &Path) -> Result<PlaceSpec, String> {
    let source =
        std::fs::canonicalize(source).map_err(|e| format!("place {}: {e}", source.display()))?;
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let kind = if source.is_dir() {
        "project"
    } else if name.ends_with(".carbon.json") {
        "carbon"
    } else if name.ends_with(".project.json") {
        "project"
    } else if name.ends_with(".rbxlx") {
        "rbxlx"
    } else if name.ends_with(".rbxl") {
        "rbxl"
    } else {
        return Err(format!(
            "place {}: expected .rbxl, .rbxlx, *.project.json, *.carbon.json or a project folder",
            source.display()
        ));
    };
    Ok(PlaceSpec {
        source,
        kind: kind.into(),
    })
}

/// default.project.json, else the one *.project.json, else the one
/// places/*.carbon.json (as `studio` picks).
fn default_place(root: &Path) -> Option<PathBuf> {
    let d = root.join("default.project.json");
    if d.is_file() {
        return Some(d);
    }
    let list = |dir: &Path, suffix: &str| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with(suffix))
            })
            .collect();
        v.sort();
        v
    };
    let projects = list(root, ".project.json");
    if projects.len() == 1 {
        return projects.into_iter().next();
    }
    let carbon = list(&root.join("places"), ".carbon.json");
    (carbon.len() == 1)
        .then(|| carbon.into_iter().next())
        .flatten()
}

/// The plan for a scenario: its `before` sessions, then itself.
pub fn build(s: &Scenario, roots: &[PathBuf], o: &Overrides) -> Result<Plan, String> {
    let place = match &o.place {
        Some(p) => place_spec(p)?,
        None => resolve_place(s, roots)?,
    };
    let mut phases = Vec::new();
    let all: Vec<&Scenario> = s.before.iter().chain(std::iter::once(s)).collect();
    for (i, sc) in all.iter().enumerate() {
        let last = i + 1 == all.len();
        phases.push(phase(sc, o, last)?);
    }
    Ok(Plan {
        format: PLAN_FORMAT.into(),
        name: s.name.clone(),
        description: s.def.description.clone(),
        known_failure: s.def.known_failure.clone(),
        place,
        phases,
    })
}

fn phase(s: &Scenario, o: &Overrides, last: bool) -> Result<Phase, String> {
    let d = &s.def;
    let clients = d.clients.unwrap_or(1);
    let timing = o.timing.or(d.timing).unwrap_or(Timing::Fixed);
    let seed = o.seed.or(d.seed).or((timing == Timing::Fixed).then_some(0));
    let mut args = d.args.clone();
    def::merge_args(&mut args, o.set.clone());
    let args = J::Object(args);
    let mut captures = d.capture.clone();
    if last {
        for (i, t) in o.shots.iter().enumerate() {
            captures.push(Capture {
                name: Some(format!("shot{}", i + 1)),
                at: *t,
                state_only: false,
            });
        }
    }
    let render = o.render.or(d.render).unwrap_or(false) || (last && !o.shots.is_empty());
    let seconds = d.seconds.unwrap_or(DEFAULT_SECONDS);
    let input_watch = !d.input.is_empty() || d.expect.iter().any(|e| e.input.is_some());

    let mut luau: Vec<LuauStep> = Vec::new();
    for c in 0..=clients {
        luau.push(LuauStep {
            name: "scenario-runtime".into(),
            side: luau::harness_side(c),
            at: 0.0,
            source: luau::prelude(&s.name, c, &args, seed, &d.probe, input_watch),
        });
    }
    for (i, st) in d.step.iter().enumerate() {
        let name = st.name.clone().unwrap_or_else(|| format!("step{}", i + 1));
        let code = match (&st.code, &st.file) {
            (Some(c), _) => c.clone(),
            (None, Some(f)) => std::fs::read_to_string(f)
                .map_err(|e| format!("{}: step {name}: {f}: {e}", s.name))?,
            (None, None) => unreachable!("validated"),
        };
        for c in def::side_clients(&st.side, clients)?
            .into_iter()
            .chain((st.side == "server").then_some(0))
        {
            luau.push(LuauStep {
                name: name.clone(),
                side: luau::harness_side(c),
                at: st.at,
                source: luau::step(&name, &code),
            });
        }
    }
    for c in &d.camera {
        luau.push(LuauStep {
            name: format!("camera@{}", c.at),
            side: luau::harness_side(c.client),
            at: c.at,
            source: luau::camera(c),
        });
    }
    for (i, c) in captures.iter().enumerate() {
        let name = c
            .name
            .clone()
            .unwrap_or_else(|| format!("capture{}", i + 1));
        luau.push(LuauStep {
            name: format!("capture {name}"),
            side: luau::harness_side(1),
            at: c.at,
            source: luau::capture(&name),
        });
        luau.push(LuauStep {
            name: format!("capture {name}"),
            side: luau::harness_side(0),
            at: c.at,
            source: luau::capture(&name),
        });
    }
    // (stable: the harness runs actions due on the same frame in this order)
    luau.sort_by(|a, b| a.at.total_cmp(&b.at));
    let captures = captures
        .into_iter()
        .enumerate()
        .map(|(i, mut c)| {
            c.name.get_or_insert_with(|| format!("capture{}", i + 1));
            c
        })
        .collect();
    let timeout_s = o.timeout_s.or(d.timeout).unwrap_or(120.0 + seconds * 6.0);
    Ok(Phase {
        name: s.name.clone(),
        timing,
        fixed_dt: (timing == Timing::Fixed).then(|| {
            o.fixed_dt
                .clone()
                .or(d.fixed_dt.clone())
                .unwrap_or_else(|| DEFAULT_DT.into())
        }),
        seed,
        epoch: d.epoch,
        rtt_ms: d.rtt_ms,
        clients,
        seconds,
        window: d.window.clone().unwrap_or_else(|| DEFAULT_WINDOW.into()),
        device: d.device.clone(),
        render,
        profile: o.profile || d.profile.unwrap_or(false),
        timeout_s,
        allow_errors: d.allow_errors.unwrap_or(false),
        args,
        luau,
        inputs: d.input.clone(),
        probes: d.probe.clone(),
        captures,
        expects: d.expect.clone(),
    })
}
