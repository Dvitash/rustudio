//! The Luau a scenario runs: the runtime (prelude.luau) for each Play side,
//! and each step, camera and capture wrapped to report through it.

use serde_json::{Value as J, json};

use super::def::{Camera, Probe, ProbeKind};

pub const PRELUDE: &str = include_str!("prelude.luau");

/// A Luau long string holding `s` (a level of `=` that `s` doesn't close).
pub fn long_string(s: &str) -> String {
    let mut eq = 1;
    while s.contains(&format!("]{}]", "=".repeat(eq))) {
        eq += 1;
    }
    let e = "=".repeat(eq);
    // (a leading newline would be dropped by the long string)
    format!("[{e}[{s}]{e}]")
}

/// Luau string literal.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\{}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The record side name: `server`, `client1`, `client2`…
pub fn side_name(client: u8) -> String {
    if client == 0 {
        "server".into()
    } else {
        format!("client{client}")
    }
}

/// The harness `--luau` side: `server` or `client:N`.
pub fn harness_side(client: u8) -> String {
    if client == 0 {
        "server".into()
    } else {
        format!("client:{client}")
    }
}

/// Default seconds between probe samples.
pub fn probe_every(p: &Probe) -> f64 {
    p.every.unwrap_or(match p.kind {
        ProbeKind::Physics => 0.25,
        ProbeKind::Animation | ProbeKind::Gui => 0.5,
        ProbeKind::Timing | ProbeKind::Value => 1.0,
    })
}

/// The client a probe runs on (0: the server).
pub fn probe_client(p: &Probe) -> u8 {
    match p.side.as_deref() {
        Some("server") => 0,
        Some("client") | None if p.kind != ProbeKind::Value => 1,
        None => 0,
        Some(s) => s
            .strip_prefix("client:")
            .and_then(|n| n.parse().ok())
            .unwrap_or(1),
    }
}

/// The runtime for one side, with its share of the probes.
pub fn prelude(
    name: &str,
    client: u8,
    args: &J,
    seed: Option<u64>,
    probes: &[Probe],
    input_watch: bool,
) -> String {
    let mine: Vec<&Probe> = probes
        .iter()
        .filter(|p| probe_client(p) == client)
        .collect();
    let cfg: Vec<J> = mine
        .iter()
        .map(|p| {
            json!({
                "name": p.key(),
                "kind": match p.kind {
                    ProbeKind::Physics => "physics",
                    ProbeKind::Animation => "animation",
                    ProbeKind::Gui => "gui",
                    ProbeKind::Timing => "timing",
                    ProbeKind::Value => "value",
                },
                "targets": p.targets,
                "every": probe_every(p),
                "at": p.at,
                "from": p.from,
                "filter": p.filter,
                "limit": p.limit,
            })
        })
        .collect();
    let config = json!({
        "name": name,
        "args": args,
        "seed": seed,
        "probes": cfg,
        "input_watch": input_watch && client >= 1,
        "anim_events": mine.iter().any(|p| p.kind == ProbeKind::Animation),
    });
    let mut out = format!(
        "local __SIDE = {}\nlocal __CLIENT = {client}\nlocal __CONFIG = {}\n",
        quote(&side_name(client)),
        long_string(&config.to_string())
    );
    out.push_str(PRELUDE);
    out.push('\n');
    for p in mine.iter().filter(|p| p.kind == ProbeKind::Value) {
        out.push_str(&format!(
            "S._probeFns[{}] = function()\n{}\nend\n",
            quote(&p.key()),
            p.code.as_deref().unwrap_or("return nil")
        ));
    }
    out.push_str("S._start()\n");
    out
}

/// A step's code run through `Scenario._step` (its error becomes a failed check).
pub fn step(name: &str, code: &str) -> String {
    format!(
        "local Scenario = _G.Scenario\nif not Scenario then error(\"scenario runtime missing on this side\") end\nScenario._step({}, function()\n{code}\nend)\n",
        quote(name)
    )
}

pub fn camera(c: &Camera) -> String {
    let v = |p: [f64; 3]| format!("Vector3.new({}, {}, {})", p[0], p[1], p[2]);
    let mut body = String::from("local cam = workspace.CurrentCamera\n");
    if c.mode.as_deref() == Some("custom") {
        body.push_str("cam.CameraType = Enum.CameraType.Custom\n");
    } else if let Some(p) = c.position {
        body.push_str("cam.CameraType = Enum.CameraType.Scriptable\n");
        match c.look_at {
            Some(l) => body.push_str(&format!("cam.CFrame = CFrame.lookAt({}, {})\n", v(p), v(l))),
            None => body.push_str(&format!("cam.CFrame = CFrame.new({})\n", v(p))),
        }
    }
    if let Some(f) = c.fov {
        body.push_str(&format!("cam.FieldOfView = {f}\n"));
    }
    body.push_str("Scenario.record(\"camera\", { cframe = cam.CFrame, fov = cam.FieldOfView, type = cam.CameraType })\n");
    step(&format!("camera@{}", c.at), &body)
}

pub fn capture(name: &str) -> String {
    step(
        &format!("capture {name}"),
        &format!("Scenario.capture({})", quote(name)),
    )
}
