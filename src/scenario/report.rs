//! Reading a session back: the `[scenario]` records from its Output, what
//! became of each input (Argus-style: did the game get it, did a GUI or
//! menu take it, did it never arrive), the expected results, and a
//! fingerprint two runs of an unchanged deterministic scenario share.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as J, json};

use super::def::{Expect, Input, Timing};
use super::plan::Phase;
use super::run::PhaseRun;

pub const MARK: &str = "[scenario] ";

/// One record printed by the scenario runtime.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub t: f64,
    /// `server`, `client1`…
    pub s: String,
    pub k: String,
    pub body: J,
}

/// The records in a --result's Output, in order.
pub fn records(result: &J) -> Vec<Record> {
    let Some(lines) = result.get("output").and_then(|o| o.as_array()) else {
        return Vec::new();
    };
    lines
        .iter()
        .filter_map(|l| l.get("text")?.as_str())
        .filter_map(|text| {
            let at = text.find(MARK)?;
            // Output adds a source location after the JSON (`  —  harness:103`).
            // Decode exactly one value; the location can also occur inside a string.
            let mut stream =
                serde_json::Deserializer::from_str(&text[at + MARK.len()..]).into_iter::<J>();
            let mut body = stream.next()?.ok()?;
            let suffix = text[at + MARK.len() + stream.byte_offset()..].trim_start();
            if !suffix.is_empty() && !suffix.starts_with('—') {
                return None;
            }
            let o = body.as_object_mut()?;
            let t = o.remove("t")?.as_f64()?;
            let s = o.remove("s")?.as_str()?.to_owned();
            let k = o.remove("k")?.as_str()?.to_owned();
            if s.is_empty() || k.is_empty() {
                return None;
            }
            Some(Record { t, s, k, body })
        })
        .collect()
}

/// What became of one input.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InputDiag {
    pub name: String,
    pub at: f64,
    pub action: String,
    /// `game`, `gui`, `dropped` or `untracked` (wheel, move, typing, focus loss).
    pub outcome: String,
    pub observed_at: Option<f64>,
    pub game_processed: Option<bool>,
    /// What took it: the focused TextBox, the menu, or the GUI object under the pointer.
    pub culprit: Option<String>,
    pub gui_at_pointer: Option<String>,
    pub bound_actions: Vec<String>,
    /// Humanoid states entered in the following second.
    pub states_after: Vec<String>,
    pub explanation: String,
}

const INPUT_EARLY: f64 = 0.1;
const INPUT_LATE: f64 = 0.75;

fn action_text(i: &Input) -> String {
    i.flags().map(|f| f.join(" ")).unwrap_or_else(|e| e)
}

/// Each input matched with what client 1's UserInputService saw.
pub fn diagnose_inputs(inputs: &[Input], recs: &[Record]) -> Vec<InputDiag> {
    let mut used = vec![false; recs.len()];
    inputs
        .iter()
        .map(|inp| {
            let name = inp.label();
            let action = action_text(inp);
            let Some((ty, key)) = inp.observed() else {
                return InputDiag {
                    name,
                    at: inp.at,
                    action,
                    outcome: "untracked".into(),
                    observed_at: None,
                    game_processed: None,
                    culprit: None,
                    gui_at_pointer: None,
                    bound_actions: Vec::new(),
                    states_after: Vec::new(),
                    explanation: "not followed (only keys, gamepad, mouse buttons and touches are)".into(),
                };
            };
            let hit = recs.iter().enumerate().find(|(i, r)| {
                !used[*i]
                    && r.s == "client1"
                    && r.k == "input"
                    && r.body.get("phase").and_then(|p| p.as_str()) == Some("began")
                    // (on a phone or tablet the left button is a finger)
                    && r.body.get("type").and_then(|t| t.as_str()).is_some_and(|t| t == ty || (t, ty) == ("Touch", "MouseButton1"))
                    && key.as_deref().is_none_or(|k| r.body.get("key").and_then(|x| x.as_str()) == Some(k))
                    && r.t >= inp.at - INPUT_EARLY
                    && r.t <= inp.at + INPUT_LATE
            });
            match hit {
                None => InputDiag {
                    name,
                    at: inp.at,
                    action,
                    outcome: "dropped".into(),
                    observed_at: None,
                    game_processed: None,
                    culprit: None,
                    gui_at_pointer: None,
                    bound_actions: Vec::new(),
                    states_after: Vec::new(),
                    explanation: format!(
                        "UserInputService on client 1 never saw {ty}{} between {:.2}s and {:.2}s (the player not in yet, the mouse held elsewhere, or the window not taking input)",
                        key.as_deref().map(|k| format!(" {k}")).unwrap_or_default(),
                        inp.at - INPUT_EARLY,
                        inp.at + INPUT_LATE
                    ),
                },
                Some((i, r)) => {
                    used[i] = true;
                    let b = &r.body;
                    let gp = b.get("gp").and_then(|g| g.as_bool()).unwrap_or(false);
                    let focus = b.get("focus").and_then(|f| f.as_str()).map(String::from);
                    let menu = b.get("menu").and_then(|m| m.as_bool()).unwrap_or(false);
                    let gui = b.get("gui").and_then(|g| g.as_str()).map(String::from);
                    let bound: Vec<String> = b
                        .get("bound")
                        .and_then(|x| x.as_array())
                        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    let states_after: Vec<String> = recs
                        .iter()
                        .filter(|s| s.s == "client1" && s.k == "state" && s.t >= r.t && s.t <= r.t + 1.0)
                        .filter_map(|s| s.body.get("new").and_then(|n| n.as_str()).map(String::from))
                        .collect();
                    let culprit = if !gp {
                        None
                    } else if let Some(f) = &focus {
                        Some(format!("TextBox {f} (focused)"))
                    } else if menu {
                        Some("the Roblox menu (GuiService.MenuIsOpen)".into())
                    } else if let Some(g) = &gui {
                        Some(format!("GUI {g}"))
                    } else {
                        Some("CoreGui or a GUI selection".into())
                    };
                    let explanation = match &culprit {
                        Some(c) => format!("{c} took it: InputBegan fired with gameProcessedEvent = true, so game scripts that skip processed input ignored it"),
                        None if bound.is_empty() => "the game's scripts got it (gameProcessedEvent = false)".into(),
                        None => format!("the game's scripts got it (gameProcessedEvent = false); bound actions: {}", bound.join(", ")),
                    };
                    InputDiag {
                        name,
                        at: inp.at,
                        action,
                        outcome: if gp { "gui" } else { "game" }.into(),
                        observed_at: Some(r.t),
                        game_processed: Some(gp),
                        culprit,
                        gui_at_pointer: gui,
                        bound_actions: bound,
                        states_after,
                        explanation,
                    }
                }
            }
        })
        .collect()
}

/// One expected result, judged.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Judged {
    pub expect: String,
    pub ok: bool,
    pub actual: J,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn describe(e: &Expect) -> String {
    if let Some(n) = &e.name {
        return n.clone();
    }
    let mut parts = Vec::new();
    if let Ok((k, v)) = e.subject() {
        parts.push(format!("{k} {v}"));
    }
    for (k, v) in [
        ("side", e.side.as_ref().map(|s| json!(s))),
        ("field", e.field.as_ref().map(|s| json!(s))),
        ("over", e.over.as_ref().map(|s| json!(s))),
        ("at", e.at.map(|x| json!(x))),
    ] {
        if let Some(v) = v {
            parts.push(format!("{k}={v}"));
        }
    }
    for (k, v) in [
        ("equals", e.equals.clone()),
        ("not_equals", e.not_equals.clone()),
        ("at_least", e.at_least.map(|x| json!(x))),
        ("at_most", e.at_most.map(|x| json!(x))),
        ("near", e.near.map(|x| json!(x))),
        ("contains", e.contains.clone()),
        ("exists", e.exists.map(|x| json!(x))),
        ("outcome", e.outcome.as_ref().map(|x| json!(x))),
        ("state", e.state.as_ref().map(|x| json!(x))),
        ("culprit", e.culprit.as_ref().map(|x| json!(x))),
    ] {
        if let Some(v) = v {
            parts.push(format!("{k} {v}"));
        }
    }
    if e.absent {
        parts.push("absent".into());
    }
    parts.join(" ")
}

fn num(v: &J) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// JSON equality with numbers compared to 1e-6.
pub fn same(a: &J, b: &J) -> bool {
    match (a, b) {
        (J::Number(_), J::Number(_)) => {
            (a.as_f64().unwrap_or(f64::NAN) - b.as_f64().unwrap_or(f64::NAN)).abs() <= 1e-6
        }
        (J::Array(x), J::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (J::Object(x), J::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

fn contains(hay: &J, needle: &J) -> bool {
    match hay {
        J::String(s) => needle.as_str().is_some_and(|n| s.contains(n)),
        J::Array(a) => a.iter().any(|x| same(x, needle)),
        J::Object(o) => needle.as_str().is_some_and(|k| o.contains_key(k)),
        _ => false,
    }
}

/// The comparisons of `e` on one value (exists is handled by the caller).
fn compare(e: &Expect, v: &J) -> bool {
    let n = num(v);
    e.equals.as_ref().is_none_or(|x| same(v, x))
        && e.not_equals.as_ref().is_none_or(|x| !same(v, x))
        && e.at_least.is_none_or(|x| n.is_some_and(|n| n >= x))
        && e.at_most.is_none_or(|x| n.is_some_and(|n| n <= x))
        && e.near
            .is_none_or(|x| n.is_some_and(|n| (n - x).abs() <= e.tolerance.unwrap_or(1e-3)))
        && e.contains.as_ref().is_none_or(|x| contains(v, x))
}

/// `a.b.1.c` inside a value (numbers index arrays from 1, as Luau does).
/// A key may hold dots itself (a probe target `Workspace.Ball`): the
/// longest key that matches wins.
pub fn field<'a>(v: &'a J, path: &str) -> Option<&'a J> {
    let parts: Vec<&str> = path.split('.').collect();
    let mut cur = v;
    let mut i = 0;
    while i < parts.len() {
        cur = match cur {
            J::Object(o) => {
                let (n, next) = (1..=parts.len() - i)
                    .rev()
                    .find_map(|n| o.get(parts[i..i + n].join(".").as_str()).map(|x| (n, x)))?;
                i += n;
                next
            }
            J::Array(a) => {
                let x = a.get(parts[i].parse::<usize>().ok()?.checked_sub(1)?)?;
                i += 1;
                x
            }
            _ => return None,
        };
    }
    Some(cur)
}

fn value_samples<'a>(e: &Expect, key: &str, recs: &'a [Record]) -> Vec<(f64, &'a J)> {
    let side = e.side.as_deref().map(record_side);
    recs.iter()
        .filter(|r| side.as_deref().is_none_or(|s| r.s == s))
        .filter(|r| match r.k.as_str() {
            "value" => r.body.get("key").and_then(|k| k.as_str()) == Some(key),
            "probe" | "capture" => r.body.get("name").and_then(|k| k.as_str()) == Some(key),
            _ => false,
        })
        .filter(|r| {
            e.from.is_none_or(|f| r.t >= f)
                && e.to.is_none_or(|t| r.t <= t)
                && e.at.is_none_or(|a| r.t <= a + 1e-9)
        })
        .filter_map(|r| {
            let v = if r.k == "capture" {
                &r.body
            } else {
                r.body.get("v")?
            };
            let v = match &e.field {
                Some(f) => field(v, f)?,
                None => v,
            };
            Some((r.t, v))
        })
        .collect()
}

/// A side as written (`client`, `client:2`) to the records' (`client1`, `client2`).
pub fn record_side(s: &str) -> String {
    match s {
        "client" => "client1".into(),
        s => s.replacen("client:", "client", 1),
    }
}

fn judge_value(e: &Expect, key: &str, recs: &[Record]) -> (bool, J, Option<String>) {
    let samples = value_samples(e, key, recs);
    if let Some(want) = e.exists {
        let ok = want == !samples.is_empty();
        if !ok || !has_value_comparison(e) {
            return (
                ok,
                json!(samples.len()),
                (!ok).then(|| format!("{} sample(s)", samples.len())),
            );
        }
    }
    if samples.is_empty() {
        return (
            false,
            J::Null,
            Some(format!(
                "no sample of {key:?}{}",
                e.field
                    .as_ref()
                    .map(|f| format!(" with field {f}"))
                    .unwrap_or_default()
            )),
        );
    }
    let over = e.over.as_deref().unwrap_or("last");
    match over {
        "any" => {
            let hit = samples.iter().find(|(_, v)| compare(e, v));
            (
                hit.is_some(),
                hit.map(|(t, v)| json!({"t": t, "v": v}))
                    .unwrap_or_else(|| json!(samples.len())),
                hit.is_none()
                    .then(|| format!("none of {} samples", samples.len())),
            )
        }
        "all" => {
            let miss = samples.iter().find(|(_, v)| !compare(e, v));
            (
                miss.is_none(),
                miss.map(|(t, v)| json!({"t": t, "v": v}))
                    .unwrap_or_else(|| json!(samples.len())),
                miss.map(|(t, _)| format!("fails at {t}s")),
            )
        }
        "count" => {
            let v = json!(samples.len());
            (compare(e, &v), v, None)
        }
        "changes" => {
            let n = samples.windows(2).filter(|w| !same(w[0].1, w[1].1)).count();
            let v = json!(n);
            (compare(e, &v), v, None)
        }
        "max" | "min" => {
            let nums: Vec<f64> = samples.iter().filter_map(|(_, v)| num(v)).collect();
            if nums.is_empty() {
                return (false, J::Null, Some("no numeric samples".into()));
            }
            let x = if over == "max" {
                nums.iter().cloned().fold(f64::MIN, f64::max)
            } else {
                nums.iter().cloned().fold(f64::MAX, f64::min)
            };
            let v = json!(x);
            (compare(e, &v), v, None)
        }
        "first" => {
            let v = samples[0].1.clone();
            (compare(e, &v), v, None)
        }
        _ => {
            let v = samples[samples.len() - 1].1.clone();
            (compare(e, &v), v, None)
        }
    }
}

fn has_value_comparison(e: &Expect) -> bool {
    e.equals.is_some()
        || e.not_equals.is_some()
        || e.at_least.is_some()
        || e.at_most.is_some()
        || e.near.is_some()
        || e.contains.is_some()
}

/// Judges one phase's expectations, plus the implicit ones: the session
/// ended with a result, every Luau check passed, and (unless allowed) no
/// error line.
pub fn judge(ph: &Phase, run: &PhaseRun, recs: &[Record], inputs: &[InputDiag]) -> Vec<Judged> {
    let mut out = Vec::new();
    let Some(result) = &run.result else {
        out.push(Judged {
            expect: "the session ends with a result".into(),
            ok: false,
            actual: json!({"exit_code": run.exit_code, "timed_out": run.timed_out}),
            note: run.error.clone(),
        });
        return out;
    };
    let probe_errors: Vec<_> = recs
        .iter()
        .filter(|r| matches!(r.k.as_str(), "probe_error" | "encode_error"))
        .collect();
    if recs.is_empty() || !probe_errors.is_empty() {
        out.push(Judged {
            expect: "the scenario runtime produces usable records".into(),
            ok: false,
            actual: json!(probe_errors),
            note: Some(if recs.is_empty() {
                "no valid [scenario] records in the session Output".into()
            } else {
                "probe or record encoding failed".into()
            }),
        });
    }
    let errors = result.get("errors").and_then(|e| e.as_u64()).unwrap_or(0);
    let explicit_errors = ph
        .expects
        .iter()
        .any(|e| e.metric.as_deref() == Some("errors"));
    if !ph.allow_errors && !explicit_errors {
        let first: Vec<&str> = result
            .get("output")
            .and_then(|o| o.as_array())
            .into_iter()
            .flatten()
            .filter(|l| l.get("level").and_then(|x| x.as_str()) == Some("error"))
            .filter_map(|l| l.get("text")?.as_str())
            .take(3)
            .collect();
        out.push(Judged {
            expect: "no error lines in the Output".into(),
            ok: errors == 0,
            actual: json!(errors),
            note: (errors > 0).then(|| {
                first
                    .iter()
                    .map(|t| t.chars().take(300).collect::<String>())
                    .collect::<Vec<_>>()
                    .join(" | ")
            }),
        });
    }
    let failed: Vec<String> = recs
        .iter()
        .filter(|r| r.k == "check" && r.body.get("ok").and_then(|o| o.as_bool()) != Some(true))
        .map(|r| {
            let name = r.body.get("name").and_then(|n| n.as_str()).unwrap_or("?");
            let detail = r.body.get("detail").map(|d| d.to_string()).or_else(|| {
                Some(format!(
                    "actual {} expected {}",
                    r.body.get("actual").cloned().unwrap_or(J::Null),
                    r.body.get("expected").cloned().unwrap_or(J::Null)
                ))
            });
            format!("{}@{}s {name}: {}", r.s, r.t, detail.unwrap_or_default())
        })
        .collect();
    let checks = recs.iter().filter(|r| r.k == "check").count();
    out.push(Judged {
        expect: format!("Luau checks pass ({checks})"),
        ok: failed.is_empty(),
        actual: json!(checks - failed.len()),
        note: (!failed.is_empty()).then(|| failed.join("; ")),
    });
    for e in &ph.expects {
        let desc = describe(e);
        let (ok, actual, note) = match e.subject() {
            Ok(("value", key)) => judge_value(e, key, recs),
            Ok(("check", name)) => {
                let list: Vec<&Record> = recs
                    .iter()
                    .filter(|r| {
                        r.k == "check"
                            && (name == "*"
                                || r.body.get("name").and_then(|n| n.as_str()) == Some(name))
                    })
                    .collect();
                let ok = !list.is_empty()
                    && list
                        .iter()
                        .all(|r| r.body.get("ok").and_then(|o| o.as_bool()) == Some(true));
                (
                    ok,
                    json!(list.iter().map(|r| r.body.clone()).collect::<Vec<_>>()),
                    list.is_empty().then(|| "no such check ran".into()),
                )
            }
            Ok(("output", text)) => {
                let lines: Vec<&str> = result
                    .get("output")
                    .and_then(|o| o.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|l| l.get("text")?.as_str())
                    .filter(|t| !t.contains(MARK) && t.contains(text))
                    .collect();
                let ok = if e.absent {
                    lines.is_empty()
                } else {
                    !lines.is_empty()
                };
                (ok, json!(lines.iter().take(3).collect::<Vec<_>>()), None)
            }
            Ok(("metric", path)) => match field(result, path) {
                Some(v) => (
                    if e.exists == Some(false) {
                        false
                    } else {
                        compare(e, v)
                    },
                    v.clone(),
                    (ph.timing == Timing::Fixed && path.starts_with("frames.")).then(|| {
                        "frame times under fixed timing are machine work, not game time".into()
                    }),
                ),
                None => (
                    e.exists == Some(false),
                    J::Null,
                    Some(format!("the result has no {path}")),
                ),
            },
            Ok(("input", name)) => match inputs.iter().find(|d| d.name == name) {
                None => (false, J::Null, Some("no such input".into())),
                Some(d) => {
                    let mut ok = e.outcome.as_deref().is_none_or(|o| o == d.outcome);
                    if let Some(st) = &e.state {
                        let within = e.within.unwrap_or(1.0);
                        let t0 = d.observed_at.unwrap_or(d.at);
                        let hit = recs.iter().any(|r| {
                            r.s == "client1"
                                && r.k == "state"
                                && r.t >= t0 - 1e-9
                                && r.t <= t0 + within
                                && r.body.get("new").and_then(|n| n.as_str()) == Some(st)
                        });
                        ok &= hit;
                    }
                    if let Some(c) = &e.culprit {
                        ok &= d.culprit.as_deref().is_some_and(|x| x.contains(c.as_str()));
                    }
                    (
                        ok,
                        serde_json::to_value(d).unwrap_or(J::Null),
                        Some(d.explanation.clone()),
                    )
                }
            },
            Ok(_) => unreachable!(),
            Err(m) => (false, J::Null, Some(m)),
        };
        out.push(Judged {
            expect: desc,
            ok,
            actual,
            note,
        });
    }
    out
}

/// Records as canonical lines for the determinism check: sorted keys,
/// numbers to 1/1000, notes and encode errors left out; times and
/// timing samples left out of real-time runs.
pub fn canonical(recs: &[Record], timing: Timing) -> Vec<String> {
    let fixed = timing == Timing::Fixed;
    let mut by_side: Vec<(&str, Vec<String>)> = Vec::new();
    for r in recs {
        if matches!(r.k.as_str(), "note" | "encode_error") {
            continue;
        }
        if !fixed
            && (r.k == "probe" && r.body.get("kind").and_then(|k| k.as_str()) == Some("timing"))
        {
            continue;
        }
        let mut o = Map::new();
        if fixed {
            o.insert("t".into(), json!(r.t));
        }
        o.insert("k".into(), json!(r.k));
        if let J::Object(b) = &r.body {
            for (k, v) in b {
                o.insert(k.clone(), v.clone());
            }
        }
        let line = canon(&J::Object(o));
        match by_side.iter_mut().find(|(s, _)| *s == r.s) {
            Some((_, v)) => v.push(line),
            None => by_side.push((r.s.as_str(), vec![line])),
        }
    }
    by_side.sort_by(|a, b| a.0.cmp(b.0));
    by_side
        .into_iter()
        .flat_map(|(s, lines)| lines.into_iter().map(move |l| format!("{s} {l}")))
        .collect()
}

/// Compact JSON with object keys sorted and numbers rounded to 1/1000.
pub fn canon(v: &J) -> String {
    match v {
        J::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|k| format!("{}:{}", J::String((*k).clone()), canon(&o[*k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        J::Array(a) => format!("[{}]", a.iter().map(canon).collect::<Vec<_>>().join(",")),
        J::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() => {
                let r = (f * 1000.0).round() / 1000.0;
                if r == 0.0 { "0".into() } else { format!("{r}") }
            }
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

pub fn fingerprint(lines: &[String]) -> String {
    let mut h = blake3::Hasher::new();
    for l in lines {
        h.update(l.as_bytes());
        h.update(b"\n");
    }
    h.finalize().to_hex()[..16].to_string()
}

/// The first place two runs' canonical lines differ.
pub fn first_difference(
    a: &[String],
    b: &[String],
) -> Option<(usize, Option<String>, Option<String>)> {
    let n = a.len().max(b.len());
    (0..n)
        .find(|i| a.get(*i) != b.get(*i))
        .map(|i| (i, a.get(i).cloned(), b.get(i).cloned()))
}

/// The frame diagnostics of one session: frame times and work from the
/// result, the in-game timing probes, CPU and memory, the profile.
pub fn frames(ph: &Phase, run: &PhaseRun, recs: &[Record]) -> J {
    let r = run.result.as_ref();
    let timing_samples: Vec<&J> = recs
        .iter()
        .filter(|x| x.k == "probe" && x.body.get("kind").and_then(|k| k.as_str()) == Some("timing"))
        .filter_map(|x| x.body.get("v"))
        .collect();
    let worst = timing_samples
        .iter()
        .filter_map(|v| v.get("max_ms").and_then(|m| m.as_f64()))
        .fold(0.0f64, f64::max);
    json!({
        "timing": match ph.timing { Timing::Fixed => "fixed", Timing::Realtime => "realtime" },
        "fixed_dt": ph.fixed_dt,
        "frames": r.and_then(|r| r.get("frames")).cloned(),
        "process": r.and_then(|r| r.get("process")).cloned(),
        "heartbeat_samples": timing_samples.len(),
        "heartbeat_worst_ms": worst,
        "wall_ms": run.wall_ms,
        "profile": run.profile.clone(),
    })
}

/// Pictures written by the session, by capture.
pub fn pictures(ph: &Phase, run: &PhaseRun) -> Vec<J> {
    let shots: Vec<String> = run
        .result
        .as_ref()
        .and_then(|r| r.get("shots"))
        .and_then(|s| s.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    ph.captures
        .iter()
        .map(|c| {
            let name = c.name.clone().unwrap_or_default();
            let want = format!("shot-{}s.png", c.at as f32);
            let file = shots.iter().find(|s| s.ends_with(&want)).cloned();
            let reason = if c.state_only {
                Some("state_only")
            } else if !ph.render {
                Some("no picture without render (state captured)")
            } else if file.is_none() {
                Some("no picture written")
            } else {
                None
            };
            json!({"name": name, "at": c.at, "picture": file, "note": reason})
        })
        .collect()
}
