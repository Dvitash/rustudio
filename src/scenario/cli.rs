//! The `rustudio scenario` command line (also the `scenario` wrapper).

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as J, json};

use super::def::{Library, Timing};
use super::plan::{self, Overrides, Plan};
use super::report::{self, InputDiag, Judged, Record};
use super::run::{self, PhaseRun, Places};

pub const REPLAY_FORMAT: &str = "rustudio-scenario-replay/1";

const HELP: &str = "\
scenario — named, composable headless play scenarios (rustudio scenario …)

usage:
  scenario list [--json]                       the scenarios here (scenarios/ at or above the folder)
  scenario show NAME [--json]                  the resolved plan: sessions, Luau, inputs, commands
  scenario run NAME|PATTERN… [options]         run them, up to --jobs at a time, and judge them
  scenario verify NAME|PATTERN… [options]      run each twice and check both runs match (determinism)
  scenario replay REPLAY.json [options]        play a recorded run again and compare it
  scenario diff A.json B.json                  compare two replay files record by record

patterns: an exact name (shop/insufficient-currency), a glob (shop/*, **) or tag:NAME.

options:
  --dir DIR          scenario folder (repeatable; also RUSTUDIO_SCENARIO_PATH)
  --jobs N           parallel instances (default: half the cores, at most 4; RUSTUDIO_SCENARIO_JOBS)
  --out DIR          where runs go (default: $TMPDIR/rustudio-scenarios/<time>-<pid>)
  --seed N           seed every session (unseeded math.random, Random.new …)
  --realtime         the wall clock instead of fixed steps (timing and device checks)
  --fixed-dt DT      the fixed step (default 1/60)
  --render           draw frames on the GPU (headless) so captures write pictures
  --shot T           also take a picture at T seconds of the last session (repeatable; renders)
  --profile          record a profiler capture of each session and report its frames
  --set KEY=VALUE    initial state override (args.KEY; VALUE read as TOML, else text)
  --place FILE       play this place (.rbxl, .rbxlx, *.project.json, *.carbon.json)
  --repeat N         run each scenario N times and compare the runs
  --timeout S        wall-clock limit per session
  --json             one JSON report on stdout: status, duration_ms, changed, errors,
                     artifacts, recovery, scenarios[…]

examples:
  scenario list
  scenario run shop/insufficient-currency
  scenario run 'shop/*' tutorial/returning-player --jobs 4
  scenario run inventory/full --set coins=500 --seed 7
  scenario verify movement/jump
  scenario run input/textbox-eats-jump --json | jq '.scenarios[0].phases[-1].inputs'
  scenario run movement/jump --render --shot 1.5
  scenario replay /tmp/rustudio-scenarios/…/movement/jump/replay.json --shot 2.25
  scenario run perf/frame-budget --realtime --profile

Each session is a child rustudio --no-ui --no-render --play (--headless with
--render) on --fixed-dt 1/60 with a seed unless the scenario says
timing = \"realtime\". Every run writes report.json and replay.json in its
folder; a failed session keeps runtime.log, output.log and result.json.
";

/// The result of one session, as reported.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseReport {
    pub name: String,
    pub dir: PathBuf,
    pub ok: bool,
    pub timing: Timing,
    pub fixed_dt: Option<String>,
    pub seed: Option<u64>,
    pub clients: u8,
    pub ended: Option<String>,
    pub seconds: Option<f64>,
    pub errors: Option<u64>,
    pub warnings: Option<u64>,
    pub records: usize,
    pub fingerprint: String,
    pub expectations: Vec<Judged>,
    pub inputs: Vec<InputDiag>,
    pub captures: Vec<J>,
    pub frames: J,
    pub command: Vec<String>,
    pub error: Option<String>,
}

/// One run of one scenario.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunReport {
    pub name: String,
    /// `passed`, `failed`, `error`, `known_failure` or `unexpected_pass`.
    pub status: String,
    pub run: usize,
    pub dir: PathBuf,
    pub duration_ms: u128,
    pub fingerprint: String,
    pub deterministic: bool,
    pub known_failure: Option<String>,
    pub phases: Vec<PhaseReport>,
    pub replay: Option<PathBuf>,
    pub error: Option<String>,
}

impl RunReport {
    pub fn passed(&self) -> bool {
        matches!(self.status.as_str(), "passed" | "known_failure")
    }
}

/// A recorded run, enough to play it again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Replay {
    pub format: String,
    pub created_unix: u64,
    pub rustudio: J,
    pub place_file: PathBuf,
    pub place_hash: Option<String>,
    pub status: String,
    pub fingerprint: String,
    /// Canonical records per session (what the determinism check compares).
    pub lines: Vec<Vec<String>>,
    pub plan: Plan,
}

#[derive(Debug, Default)]
struct Opts {
    dirs: Vec<PathBuf>,
    jobs: Option<usize>,
    out: Option<PathBuf>,
    json: bool,
    repeat: usize,
    o: Overrides,
    rest: Vec<String>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        repeat: 1,
        ..Default::default()
    };
    let mut it = args.iter();
    let need = |it: &mut std::slice::Iter<String>, f: &str| {
        it.next()
            .cloned()
            .ok_or_else(|| format!("{f} needs a value"))
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dir" => o.dirs.push(need(&mut it, a)?.into()),
            "--jobs" | "-j" => {
                o.jobs = Some(
                    need(&mut it, a)?
                        .parse()
                        .ok()
                        .filter(|n: &usize| *n > 0)
                        .ok_or("--jobs: a positive number")?,
                )
            }
            "--out" => o.out = Some(need(&mut it, a)?.into()),
            "--json" => o.json = true,
            "--seed" => {
                o.o.seed = Some(
                    rustudio_core::sim_clock::parse_seed(&need(&mut it, a)?)
                        .ok_or("--seed: an unsigned integer")?,
                )
            }
            "--realtime" => o.o.timing = Some(Timing::Realtime),
            "--fixed" => o.o.timing = Some(Timing::Fixed),
            "--fixed-dt" => {
                let v = need(&mut it, a)?;
                rustudio_core::sim_clock::parse_dt(&v)
                    .ok_or(format!("--fixed-dt {v:?}: 1/60, 0.0166 or 60hz"))?;
                o.o.fixed_dt = Some(v);
                o.o.timing = Some(Timing::Fixed);
            }
            "--render" => o.o.render = Some(true),
            "--no-render" => o.o.render = Some(false),
            "--profile" => o.o.profile = true,
            "--shot" => {
                let v = need(&mut it, a)?;
                o.o.shots.push(
                    v.parse()
                        .ok()
                        .filter(|t: &f64| t.is_finite() && *t >= 0.0)
                        .ok_or(format!("--shot {v:?}: seconds"))?,
                );
            }
            "--set" => {
                let v = need(&mut it, a)?;
                let (k, val) = v.split_once('=').ok_or(format!("--set {v:?}: KEY=VALUE"))?;
                let j = toml::from_str::<Map<String, J>>(&format!("v = {val}"))
                    .ok()
                    .and_then(|mut m| m.remove("v"))
                    .unwrap_or_else(|| J::String(val.to_string()));
                set_path(&mut o.o.set, k.trim(), j);
            }
            "--place" => o.o.place = Some(PathBuf::from(need(&mut it, a)?)),
            "--repeat" => {
                o.repeat = need(&mut it, a)?
                    .parse()
                    .ok()
                    .filter(|n: &usize| *n > 0)
                    .ok_or("--repeat: a positive number")?
            }
            "--timeout" => {
                o.o.timeout_s = Some(
                    need(&mut it, a)?
                        .parse()
                        .map_err(|_| "--timeout: seconds")?,
                )
            }
            f if f.starts_with('-') => return Err(format!("unknown option {f}")),
            _ => o.rest.push(a.clone()),
        }
    }
    Ok(o)
}

/// `a.b=1` sets args.a.b.
fn set_path(m: &mut Map<String, J>, key: &str, v: J) {
    match key.split_once('.') {
        Some((head, tail)) => {
            let e = m
                .entry(head.to_string())
                .or_insert_with(|| J::Object(Map::new()));
            if !e.is_object() {
                *e = J::Object(Map::new());
            }
            set_path(e.as_object_mut().unwrap(), tail, v);
        }
        None => {
            m.insert(key.to_string(), v);
        }
    }
}

pub fn run(args: &[String]) -> i32 {
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) => (c.as_str(), r),
        None => {
            print!("{HELP}");
            return 2;
        }
    };
    if matches!(cmd, "-h" | "--help" | "help") {
        print!("{HELP}");
        return 0;
    }
    let o = match parse(rest) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("scenario: {e}\n\n{HELP}");
            return 2;
        }
    };
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let lib = Library::discover(&o.dirs, &cwd);
    let r = match cmd {
        "list" => list(&lib, &o),
        "show" => show(&lib, &o),
        "run" => run_cmd(&lib, &o, o.repeat),
        "verify" => run_cmd(&lib, &o, o.repeat.max(2)),
        "replay" => replay(&o),
        "diff" => diff(&o),
        other => Err((
            2,
            format!("unknown command {other:?} (list, show, run, verify, replay, diff)"),
        )),
    };
    match r {
        Ok(code) => code,
        Err((code, msg)) => {
            if o.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "status": "error",
                        "duration_ms": 0,
                        "changed": false,
                        "errors": [msg],
                        "artifacts": [],
                        "recovery": "scenario list shows the scenarios; scenario show NAME checks one",
                    }))
                    .unwrap_or_default()
                );
            } else {
                eprintln!("scenario: {msg}");
            }
            code
        }
    }
}

type CmdResult = Result<i32, (i32, String)>;

fn list(lib: &Library, o: &Opts) -> CmdResult {
    let entries = lib.entries();
    if o.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "status": "ok",
                "duration_ms": 0,
                "changed": false,
                "errors": [],
                "artifacts": [],
                "recovery": null,
                "roots": lib.roots,
                "scenarios": entries,
            }))
            .unwrap_or_default()
        );
        return Ok(0);
    }
    if lib.roots.is_empty() {
        return Err((
            2,
            "no scenarios/ folder at or above this folder (pass --dir DIR)".into(),
        ));
    }
    let width = entries.iter().map(|e| e.name.len()).max().unwrap_or(0);
    for e in &entries {
        let base = if e.is_abstract { " (base)" } else { "" };
        let tags = if e.tags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", e.tags.join(", "))
        };
        println!(
            "{:width$}  {}{base}{tags}",
            e.name,
            e.description.as_deref().unwrap_or("")
        );
    }
    eprintln!(
        "{} scenario(s) in {}",
        entries.len(),
        lib.roots
            .iter()
            .map(|r| r.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(0)
}

fn show(lib: &Library, o: &Opts) -> CmdResult {
    let [name] = o.rest.as_slice() else {
        return Err((2, "show takes one scenario name".into()));
    };
    let s = lib.load(name).map_err(|e| (2, e))?;
    let p = plan::build(&s, &lib.roots, &o.o).map_err(|e| (2, e))?;
    if o.json {
        println!("{}", serde_json::to_string_pretty(&p).unwrap_or_default());
        return Ok(0);
    }
    println!("{}: {}", p.name, p.description.as_deref().unwrap_or(""));
    println!("place: {} ({})", p.place.source.display(), p.place.kind);
    if let Some(k) = &p.known_failure {
        println!("known failure: {k}");
    }
    let dir = PathBuf::from("<run>");
    for (i, ph) in p.phases.iter().enumerate() {
        println!(
            "\nsession {} of {}: {} — {} client(s), {}s, {}{}, window {}{}",
            i + 1,
            p.phases.len(),
            ph.name,
            ph.clients,
            ph.seconds,
            match ph.timing {
                Timing::Fixed => format!(
                    "fixed {}",
                    ph.fixed_dt.as_deref().unwrap_or(plan::DEFAULT_DT)
                ),
                Timing::Realtime => "realtime".into(),
            },
            ph.seed.map(|s| format!(" seed {s}")).unwrap_or_default(),
            ph.window,
            if ph.render {
                ", rendered"
            } else {
                ", no renderer"
            }
        );
        println!("  args: {}", ph.args);
        for l in ph.luau.iter().filter(|l| l.name != "scenario-runtime") {
            println!("  {:>6.2}s  luau  {:<9} {}", l.at, l.side, l.name);
        }
        for inp in &ph.inputs {
            println!(
                "  {:>6.2}s  input {:<9} {}",
                inp.at,
                inp.label(),
                inp.flags().map(|f| f.join(" ")).unwrap_or_else(|e| e)
            );
        }
        for pr in &ph.probes {
            println!(
                "  probe {} ({:?}) every {}s on {}",
                pr.key(),
                pr.kind,
                super::luau::probe_every(pr),
                super::luau::side_name(super::luau::probe_client(pr))
            );
        }
        for c in &ph.captures {
            println!(
                "  {:>6.2}s  capture {}",
                c.at,
                c.name.as_deref().unwrap_or("")
            );
        }
        for e in &ph.expects {
            println!(
                "  expect {}",
                serde_json::to_string(e)
                    .unwrap_or_default()
                    .replace(",\"absent\":false", "")
            );
        }
        let (args, env) = ph
            .command(
                &std::env::temp_dir().join("rustudio-scenario-show"),
                &dir.join("datastore"),
            )
            .map_err(|e| (2, e))?;
        let env_s: Vec<String> = env
            .iter()
            .filter(|(k, _)| k != "RUSTUDIO_TEST_ARGS")
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        println!(
            "  command: {} rustudio PLACE {}",
            env_s.join(" "),
            args.join(" ")
        );
    }
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("rustudio-scenario-show"));
    Ok(0)
}

fn default_out() -> PathBuf {
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    std::env::temp_dir()
        .join("rustudio-scenarios")
        .join(format!("{stamp}-{}", std::process::id()))
}

fn exe() -> Result<PathBuf, (i32, String)> {
    std::env::current_exe().map_err(|e| (2, format!("can't find the rustudio executable: {e}")))
}

/// Builds the report for one run of a plan.
pub fn report_run(
    plan: &Plan,
    run_no: usize,
    dir: &Path,
    runs: &[PhaseRun],
    place: Option<&Path>,
    started: Instant,
    error: Option<String>,
) -> (RunReport, Option<Replay>) {
    let mut phases = Vec::new();
    let mut lines_all = Vec::new();
    for (ph, r) in plan.phases.iter().zip(runs) {
        let recs: Vec<Record> = r.result.as_ref().map(report::records).unwrap_or_default();
        let inputs = report::diagnose_inputs(&ph.inputs, &recs);
        let expectations = report::judge(ph, r, &recs, &inputs);
        let mut lines = report::canonical(&recs, ph.timing);
        // (the session's own outcome counts too)
        if let Some(res) = &r.result {
            lines.push(format!(
                "~ ended={} errors={} warnings={}",
                res.get("ended").cloned().unwrap_or(J::Null),
                res.get("errors").cloned().unwrap_or(J::Null),
                res.get("warnings").cloned().unwrap_or(J::Null)
            ));
        }
        for d in &inputs {
            lines.push(format!(
                "~ input {} {} {}",
                d.name,
                d.outcome,
                d.culprit.as_deref().unwrap_or("-")
            ));
        }
        let ok = expectations.iter().all(|j| j.ok);
        phases.push(PhaseReport {
            name: ph.name.clone(),
            dir: r.dir.clone(),
            ok,
            timing: ph.timing,
            fixed_dt: ph.fixed_dt.clone(),
            seed: ph.seed,
            clients: ph.clients,
            ended: r
                .result
                .as_ref()
                .and_then(|x| x.get("ended")?.as_str().map(String::from)),
            seconds: r.result.as_ref().and_then(|x| x.get("seconds")?.as_f64()),
            errors: r.result.as_ref().and_then(|x| x.get("errors")?.as_u64()),
            warnings: r.result.as_ref().and_then(|x| x.get("warnings")?.as_u64()),
            records: recs.len(),
            fingerprint: report::fingerprint(&lines),
            expectations,
            inputs,
            captures: report::pictures(ph, r),
            frames: report::frames(ph, r, &recs),
            command: r.command.clone(),
            error: r.error.clone(),
        });
        lines_all.push(lines);
    }
    let complete = error.is_none()
        && !phases.is_empty()
        && runs.len() == plan.phases.len()
        && phases.iter().all(|p| p.records > 0)
        && runs
            .iter()
            .all(|r| r.result.is_some() && r.error.is_none() && r.exit_code == Some(0));
    let all_ok = complete && phases.iter().all(|p| p.ok);
    let status = match (&plan.known_failure, complete, all_ok) {
        (_, false, _) => "error",
        (Some(_), true, false) => "known_failure",
        (Some(_), true, true) => "unexpected_pass",
        (None, true, true) => "passed",
        (None, true, false) => "failed",
    };
    let flat: Vec<String> = lines_all
        .iter()
        .enumerate()
        .flat_map(|(i, l)| l.iter().map(move |x| format!("{i} {x}")))
        .collect();
    let fingerprint = report::fingerprint(&flat);
    let deterministic = plan.phases.iter().all(|p| p.deterministic());
    let replay_path = dir.join("replay.json");
    let replay = place.map(|pf| Replay {
        format: REPLAY_FORMAT.into(),
        created_unix: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        rustudio: json!({
            "version": env!("CARGO_PKG_VERSION"),
            "commit": option_env!("RUSTUDIO_GIT_SHA").or(option_env!("RUSTUDIO_GIT")),
        }),
        place_file: pf.to_path_buf(),
        place_hash: std::fs::read(pf)
            .ok()
            .map(|b| blake3::hash(&b).to_hex()[..16].to_string()),
        status: status.into(),
        fingerprint: fingerprint.clone(),
        lines: lines_all,
        plan: plan.clone(),
    });
    let rep = RunReport {
        name: plan.name.clone(),
        status: status.into(),
        run: run_no,
        dir: dir.to_path_buf(),
        duration_ms: started.elapsed().as_millis(),
        fingerprint,
        deterministic,
        known_failure: plan.known_failure.clone(),
        phases,
        replay: replay.as_ref().map(|_| replay_path.clone()),
        error,
    };
    if let Some(r) = &replay {
        let _ = std::fs::write(
            &replay_path,
            serde_json::to_string_pretty(r).unwrap_or_default(),
        );
    }
    let _ = std::fs::write(
        dir.join("report.json"),
        serde_json::to_string_pretty(&rep).unwrap_or_default(),
    );
    (rep, replay)
}

/// Runs one plan once into `dir`.
fn execute(
    plan: &Plan,
    run_no: usize,
    dir: &Path,
    places: &Places,
    exe: &Path,
) -> (RunReport, Option<Replay>) {
    let started = Instant::now();
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(
        dir.join("plan.json"),
        serde_json::to_string_pretty(plan).unwrap_or_default(),
    );
    match run::run_plan(plan, dir, places, exe) {
        Ok((place, runs)) => report_run(plan, run_no, dir, &runs, Some(&place), started, None),
        Err(e) => report_run(plan, run_no, dir, &[], None, started, Some(e)),
    }
}

/// Two runs' replays compared: None when they match.
fn divergence(a: &Replay, b: &Replay) -> Option<J> {
    if a.status == "error" || b.status == "error" {
        return Some(json!({"error": "incomplete scenario evidence; cannot compare runs"}));
    }
    if a.fingerprint == b.fingerprint {
        return None;
    }
    for (i, (la, lb)) in a.lines.iter().zip(&b.lines).enumerate() {
        if let Some((n, x, y)) = report::first_difference(la, lb) {
            return Some(json!({"session": i + 1, "record": n, "first": x, "second": y}));
        }
    }
    Some(json!({"sessions": [a.lines.len(), b.lines.len()]}))
}

fn run_cmd(lib: &Library, o: &Opts, repeat: usize) -> CmdResult {
    if o.rest.is_empty() {
        return Err((
            2,
            "name a scenario or pattern (scenario list shows them)".into(),
        ));
    }
    let started = Instant::now();
    let names = lib.select(&o.rest).map_err(|e| (2, e))?;
    let mut plans = Vec::new();
    for n in &names {
        let s = lib.load(n).map_err(|e| (2, e))?;
        plans.push(plan::build(&s, &lib.roots, &o.o).map_err(|e| (2, e))?);
    }
    let out = o.out.clone().unwrap_or_else(default_out);
    std::fs::create_dir_all(&out).map_err(|e| (2, format!("{}: {e}", out.display())))?;
    let exe = exe()?;
    let places = Places::new(out.join("places"));
    let jobs = o.jobs.unwrap_or_else(run::default_jobs);
    let work: Vec<(usize, usize)> = (0..plans.len())
        .flat_map(|p| (1..=repeat).map(move |r| (p, r)))
        .collect();
    if !o.json {
        eprintln!(
            "running {} scenario run(s), {} at a time, into {}",
            work.len(),
            jobs.min(work.len()),
            out.display()
        );
    }
    let results = run::pool(work.clone(), jobs, |(p, r)| {
        let plan = &plans[*p];
        let mut dir = out.join(&plan.name);
        if repeat > 1 {
            dir = dir.join(format!("run-{r}"));
        }
        let res = execute(plan, *r, &dir, &places, &exe);
        if !o.json {
            print_run(&res.0);
        }
        res
    });
    // determinism: every repeat against the first
    let mut determinism = Vec::new();
    let mut diverged_fail = false;
    if repeat > 1 {
        for (p, plan) in plans.iter().enumerate() {
            let mine: Vec<&(RunReport, Option<Replay>)> = work
                .iter()
                .zip(&results)
                .filter(|((pp, _), _)| *pp == p)
                .map(|(_, r)| r)
                .collect();
            let Some(first) = mine.first().and_then(|r| r.1.as_ref()) else {
                continue;
            };
            let mut diffs = Vec::new();
            for (i, r) in mine.iter().enumerate().skip(1) {
                if let Some(rep) = &r.1 {
                    if let Some(d) = divergence(first, rep) {
                        diffs.push(json!({"run": i + 1, "difference": d}));
                    }
                }
            }
            let deterministic = plan.phases.iter().all(|ph| ph.deterministic());
            if !diffs.is_empty() && deterministic {
                diverged_fail = true;
            }
            let entry = json!({
                "name": plan.name,
                "runs": mine.len(),
                "same": diffs.is_empty(),
                "deterministic": deterministic,
                "fingerprints": mine.iter().map(|r| r.0.fingerprint.clone()).collect::<Vec<_>>(),
                "differences": diffs,
            });
            if !o.json {
                match (diffs.is_empty(), deterministic) {
                    (true, _) => eprintln!(
                        "SAME  {}: {} runs, fingerprint {}",
                        plan.name,
                        mine.len(),
                        first.fingerprint
                    ),
                    (false, true) => eprintln!(
                        "DIFF  {}: {}",
                        plan.name,
                        serde_json::to_string(&entry["differences"]).unwrap_or_default()
                    ),
                    (false, false) => eprintln!(
                        "diff  {} (realtime, not expected to match): {}",
                        plan.name,
                        serde_json::to_string(&entry["differences"]).unwrap_or_default()
                    ),
                }
            }
            determinism.push(entry);
        }
    }
    let reports: Vec<&RunReport> = results.iter().map(|r| &r.0).collect();
    let failed: Vec<&&RunReport> = reports.iter().filter(|r| !r.passed()).collect();
    let code = i32::from(!failed.is_empty() || diverged_fail);
    let mut errors: Vec<String> = failed
        .iter()
        .map(|r| {
            let bad: Vec<String> = r
                .phases
                .iter()
                .flat_map(|p| {
                    p.expectations
                        .iter()
                        .filter(|j| !j.ok)
                        .map(|j| format!("{}: {}", p.name, j.expect))
                })
                .collect();
            format!(
                "{} {}: {}",
                r.name,
                r.status,
                if bad.is_empty() {
                    r.error.clone().unwrap_or_default()
                } else {
                    bad.join("; ")
                }
            )
        })
        .collect();
    if diverged_fail {
        errors.push("deterministic runs differ (see determinism)".into());
    }
    let artifacts: Vec<PathBuf> = reports
        .iter()
        .flat_map(|r| [Some(r.dir.join("report.json")), r.replay.clone()])
        .flatten()
        .collect();
    if o.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "status": if code == 0 { "passed" } else { "failed" },
                "duration_ms": started.elapsed().as_millis(),
                "changed": false,
                "errors": errors,
                "artifacts": artifacts,
                "recovery": recovery(&failed),
                "out": out,
                "jobs": jobs,
                "scenarios": reports,
                "determinism": determinism,
            }))
            .unwrap_or_default()
        );
    } else {
        let passed = reports.len() - failed.len();
        eprintln!(
            "{passed}/{} passed in {:.1}s; reports under {}",
            reports.len(),
            started.elapsed().as_secs_f64(),
            out.display()
        );
        if let Some(r) = recovery(&failed) {
            eprintln!("{r}");
        }
    }
    Ok(code)
}

fn recovery(failed: &[&&RunReport]) -> Option<String> {
    let r = failed.first()?;
    let log = r
        .phases
        .iter()
        .find(|p| !p.ok)
        .map(|p| p.dir.join("runtime.log"));
    Some(format!(
        "look at {}{}; rerun one with `scenario run {}`; play the exact run again with `scenario replay {}`",
        r.dir.join("report.json").display(),
        log.map(|l| format!(" and {}", l.display()))
            .unwrap_or_default(),
        r.name,
        r.replay
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<replay.json>".into())
    ))
}

fn print_run(r: &RunReport) {
    let tag = match r.status.as_str() {
        "passed" => "PASS ",
        "known_failure" => "KNOWN",
        "unexpected_pass" => "XPASS",
        "error" => "ERROR",
        _ => "FAIL ",
    };
    let first = r.phases.last();
    let mode = first
        .map(|p| match p.timing {
            Timing::Fixed => format!(
                "fixed {}{}",
                p.fixed_dt.as_deref().unwrap_or(""),
                p.seed.map(|s| format!(" seed {s}")).unwrap_or_default()
            ),
            Timing::Realtime => "realtime".into(),
        })
        .unwrap_or_default();
    let run = if r.run > 1 {
        format!(" run {}", r.run)
    } else {
        String::new()
    };
    let mut out = format!(
        "{tag} {}{run}  ({} session(s), {:.1}s, {mode}, fingerprint {})\n",
        r.name,
        r.phases.len(),
        r.duration_ms as f64 / 1000.0,
        r.fingerprint
    );
    if let Some(e) = &r.error {
        out.push_str(&format!("      {e}\n"));
    }
    if let Some(k) = &r.known_failure {
        out.push_str(&format!("      known failure: {k}\n"));
    }
    for p in &r.phases {
        if r.phases.len() > 1 {
            out.push_str(&format!(
                "   session {}: {}\n",
                p.name,
                if p.ok { "ok" } else { "failed" }
            ));
        }
        for j in &p.expectations {
            if !j.ok || r.status != "passed" {
                out.push_str(&format!(
                    "      {} {}  (actual {}){}\n",
                    if j.ok { "ok  " } else { "FAIL" },
                    j.expect,
                    short(&j.actual),
                    j.note
                        .as_ref()
                        .map(|n| format!(" — {n}"))
                        .unwrap_or_default()
                ));
            }
        }
        for d in p.inputs.iter().filter(|d| d.outcome != "untracked") {
            out.push_str(&format!(
                "      input {} @{}s: {}{}{}\n",
                d.name,
                d.at,
                d.outcome,
                d.culprit
                    .as_ref()
                    .map(|c| format!(" by {c}"))
                    .unwrap_or_default(),
                if d.states_after.is_empty() {
                    String::new()
                } else {
                    format!(" → {}", d.states_after.join(", "))
                }
            ));
        }
        for c in &p.captures {
            if let Some(pic) = c.get("picture").and_then(|p| p.as_str()) {
                out.push_str(&format!(
                    "      capture {}: {pic}\n",
                    c["name"].as_str().unwrap_or("")
                ));
            }
        }
        if let Some(err) = &p.error {
            out.push_str(&format!("      {err}\n"));
        }
    }
    out.push_str(&format!("      {}\n", r.dir.join("report.json").display()));
    print!("{out}");
}

fn short(v: &J) -> String {
    let s = v.to_string();
    if s.chars().count() > 160 {
        format!("{}…", s.chars().take(160).collect::<String>())
    } else {
        s
    }
}

fn read_replay(p: &Path) -> Result<Replay, (i32, String)> {
    let text = std::fs::read_to_string(p).map_err(|e| (2, format!("{}: {e}", p.display())))?;
    let r: Replay = serde_json::from_str(&text)
        .map_err(|e| (2, format!("{}: not a scenario replay: {e}", p.display())))?;
    if r.lines.is_empty()
        || r.lines.len() != r.plan.phases.len()
        || r.lines
            .iter()
            .any(|session| !session.iter().any(|line| !line.starts_with("~ ")))
    {
        return Err((
            2,
            format!(
                "{}: missing scenario records; record a fresh run",
                p.display()
            ),
        ));
    }
    if r.format != REPLAY_FORMAT {
        return Err((
            2,
            format!(
                "{}: format {:?}, this rustudio reads {REPLAY_FORMAT:?}",
                p.display(),
                r.format
            ),
        ));
    }
    Ok(r)
}

fn replay(o: &Opts) -> CmdResult {
    let [file] = o.rest.as_slice() else {
        return Err((2, "replay takes one replay.json".into()));
    };
    let started = Instant::now();
    let rec = read_replay(Path::new(file))?;
    let mut plan = rec.plan.clone();
    // (the recorded plan, with only what the command line asks changed)
    let last = plan.phases.len().saturating_sub(1);
    for (i, ph) in plan.phases.iter_mut().enumerate() {
        if let Some(s) = o.o.seed {
            ph.seed = Some(s);
        }
        if let Some(r) = o.o.render {
            ph.render = r;
        }
        if let Some(t) = o.o.timeout_s {
            ph.timeout_s = t;
        }
        ph.profile |= o.o.profile;
        if i == last && !o.o.shots.is_empty() {
            ph.render = true;
            for (k, t) in o.o.shots.iter().enumerate() {
                let name = format!("shot{}", k + 1);
                ph.captures.push(super::def::Capture {
                    name: Some(name.clone()),
                    at: *t,
                    state_only: false,
                });
                ph.luau.push(plan::LuauStep {
                    name: format!("capture {name}"),
                    side: super::luau::harness_side(1),
                    at: *t,
                    source: super::luau::capture(&name),
                });
                ph.luau.push(plan::LuauStep {
                    name: format!("capture {name}"),
                    side: super::luau::harness_side(0),
                    at: *t,
                    source: super::luau::capture(&name),
                });
            }
            ph.luau.sort_by(|a, b| a.at.total_cmp(&b.at));
        }
    }
    if let Some(p) = &o.o.place {
        plan.place = plan::place_spec(p).map_err(|e| (2, e))?;
    }
    let out = o.out.clone().unwrap_or_else(default_out);
    let dir = out.join(&plan.name);
    let places = Places::new(out.join("places"));
    let (rep, new) = execute(&plan, 1, &dir, &places, &exe()?);
    // Extra captures add records; compare what both runs have.
    let added_captures = !o.o.shots.is_empty();
    let place_changed = new.as_ref().and_then(|n| n.place_hash.clone()) != rec.place_hash;
    let diff = new.as_ref().and_then(|n| {
        if added_captures {
            let strip = |r: &Replay| -> Vec<Vec<String>> {
                r.lines.iter().map(|l| l.iter().filter(|x| !x.contains("\"name\":\"shot") && !x.contains("capture shot")).cloned().collect()).collect()
            };
            let (a, b) = (strip(&rec), strip(n));
            a.iter().zip(&b).enumerate().find_map(|(i, (x, y))| report::first_difference(x, y).map(|(k, p, q)| json!({"session": i + 1, "record": k, "recorded": p, "replayed": q})))
        } else {
            divergence(&rec, n).map(|d| {
                let mut d = d;
                if let Some(o) = d.as_object_mut() {
                    if let Some(v) = o.remove("first") {
                        o.insert("recorded".into(), v);
                    }
                    if let Some(v) = o.remove("second") {
                        o.insert("replayed".into(), v);
                    }
                }
                d
            })
        }
    });
    let deterministic = plan.phases.iter().all(|p| p.deterministic());
    let reproduced = diff.is_none() && new.is_some() && rep.status != "error";
    let code = i32::from(!rep.passed() || (deterministic && !reproduced));
    if o.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "status": if code == 0 { "passed" } else { "failed" },
                "duration_ms": started.elapsed().as_millis(),
                "changed": false,
                "errors": if reproduced { Vec::<String>::new() } else { vec![format!("replay differs from the recording: {}", diff.clone().unwrap_or(J::Null))] },
                "artifacts": [rep.dir.join("report.json"), rep.dir.join("replay.json")],
                "recovery": (!reproduced).then_some("compare the two runs with `scenario diff RECORDED.json REPLAYED.json`; a changed place or rustudio build also changes runs"),
                "reproduced": reproduced,
                "place_changed": place_changed,
                "recorded": {"fingerprint": rec.fingerprint, "status": rec.status},
                "replayed": rep,
                "difference": diff,
            }))
            .unwrap_or_default()
        );
    } else {
        print_run(&rep);
        match (&diff, place_changed) {
            (None, _) if new.is_some() => eprintln!(
                "reproduced: same records as the recording ({})",
                rec.fingerprint
            ),
            (Some(d), changed) => eprintln!(
                "differs from the recording{}: {}",
                if changed {
                    " (the place changed since)"
                } else {
                    ""
                },
                serde_json::to_string(d).unwrap_or_default()
            ),
            _ => eprintln!("the replay did not finish"),
        }
    }
    Ok(code)
}

fn diff(o: &Opts) -> CmdResult {
    let [a, b] = o.rest.as_slice() else {
        return Err((2, "diff takes two replay.json files".into()));
    };
    let (ra, rb) = (read_replay(Path::new(a))?, read_replay(Path::new(b))?);
    let d = divergence(&ra, &rb);
    if o.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "status": if d.is_none() { "same" } else { "different" },
                "duration_ms": 0,
                "changed": false,
                "errors": [],
                "artifacts": [a, b],
                "recovery": null,
                "fingerprints": [ra.fingerprint, rb.fingerprint],
                "difference": d,
            }))
            .unwrap_or_default()
        );
    } else {
        match &d {
            None => println!("same ({})", ra.fingerprint),
            Some(d) => println!(
                "different ({} vs {}): {}",
                ra.fingerprint,
                rb.fingerprint,
                serde_json::to_string_pretty(d).unwrap_or_default()
            ),
        }
    }
    Ok(i32::from(d.is_some()))
}
