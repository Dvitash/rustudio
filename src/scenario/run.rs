//! Running plans: the place built once, each phase a child rustudio
//! (`--no-ui --no-render` unless it renders) with a wall-clock limit, and
//! up to `jobs` scenarios at a time.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value as J;

use super::plan::{self, Phase, PlaceSpec, Plan};

/// What one phase's child left behind.
#[derive(Debug, Clone)]
pub struct PhaseRun {
    pub dir: PathBuf,
    /// The child's --result JSON (None: it crashed or timed out).
    pub result: Option<J>,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub wall_ms: u128,
    pub command: Vec<String>,
    /// The profiler report (with `profile`).
    pub profile: Option<J>,
    pub error: Option<String>,
}

/// Places built in this invocation, by source (built once, shared).
#[derive(Default)]
pub struct Places {
    built: Mutex<HashMap<PlaceSpec, Arc<Mutex<Option<Result<PathBuf, String>>>>>>,
    dir: PathBuf,
}

impl Places {
    pub fn new(dir: PathBuf) -> Places {
        Places {
            built: Mutex::new(HashMap::new()),
            dir,
        }
    }

    /// The place file to open (building a project once).
    pub fn get(&self, spec: &PlaceSpec) -> Result<PathBuf, String> {
        let cell = self
            .built
            .lock()
            .unwrap()
            .entry(spec.clone())
            .or_default()
            .clone();
        let mut slot = cell.lock().unwrap();
        if slot.is_none() {
            *slot = Some(build_place(spec, &self.dir));
        }
        slot.clone().unwrap()
    }
}

fn build_place(spec: &PlaceSpec, dir: &Path) -> Result<PathBuf, String> {
    match spec.kind.as_str() {
        "rbxl" | "rbxlx" => Ok(spec.source.clone()),
        kind => {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let stem = blake3::hash(spec.source.to_string_lossy().as_bytes()).to_hex();
            let out = dir.join(format!("place-{}.rbxl", &stem[..12]));
            if kind == "carbon" {
                let root =
                    crate::project::repo_root(spec.source.parent().unwrap_or(Path::new(".")));
                let st = std::process::Command::new("carbon")
                    .arg("build")
                    .arg(&spec.source)
                    .arg("-o")
                    .arg(&out)
                    .arg("-y")
                    .current_dir(root)
                    .output()
                    .map_err(|e| format!("carbon build {}: {e}", spec.source.display()))?;
                if !st.status.success() {
                    return Err(format!(
                        "carbon build {} failed: {}",
                        spec.source.display(),
                        String::from_utf8_lossy(&st.stderr).trim()
                    ));
                }
                return Ok(out);
            }
            let file = if spec.source.is_dir() {
                crate::project::project_files(&spec.source)
                    .into_iter()
                    .next()
                    .ok_or_else(|| format!("no *.project.json in {}", spec.source.display()))?
            } else {
                spec.source.clone()
            };
            let (mut doc, _) = crate::project_sync::open(&file)?;
            doc.save_to(&out)
                .map_err(|e| format!("build {}: {e}", file.display()))?;
            Ok(out)
        }
    }
}

/// Runs a plan's phases in order (they share one DataStore folder).
pub fn run_plan(
    plan: &Plan,
    dir: &Path,
    places: &Places,
    exe: &Path,
) -> Result<(PathBuf, Vec<PhaseRun>), String> {
    let place = places.get(&plan.place)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let datastore = dir.join("datastore");
    // (a fresh save for every run: phases share it, runs never do)
    let _ = std::fs::remove_dir_all(&datastore);
    std::fs::create_dir_all(&datastore).map_err(|e| format!("{}: {e}", datastore.display()))?;
    let mut runs = Vec::new();
    for (i, ph) in plan.phases.iter().enumerate() {
        let pdir = if plan.phases.len() == 1 {
            dir.join("session")
        } else {
            dir.join(format!("{}-{}", i + 1, ph.name.replace('/', "_")))
        };
        let r = run_phase(ph, &place, &pdir, &datastore, exe);
        let failed = r.result.is_none();
        runs.push(r);
        // (a later session needs this one's saves)
        if failed {
            break;
        }
    }
    Ok((place, runs))
}

pub fn run_phase(ph: &Phase, place: &Path, dir: &Path, datastore: &Path, exe: &Path) -> PhaseRun {
    let _ = std::fs::remove_dir_all(dir);
    let mut out = PhaseRun {
        dir: dir.to_path_buf(),
        result: None,
        exit_code: None,
        timed_out: false,
        wall_ms: 0,
        command: Vec::new(),
        profile: None,
        error: None,
    };
    if let Err(e) = std::fs::create_dir_all(dir) {
        out.error = Some(format!("{}: {e}", dir.display()));
        return out;
    }
    let (args, env) = match ph.command(dir, datastore) {
        Ok(x) => x,
        Err(e) => {
            out.error = Some(e);
            return out;
        }
    };
    out.command = std::iter::once(plan::path_str(exe))
        .chain(std::iter::once(plan::path_str(place)))
        .chain(args.iter().cloned())
        .collect();
    let log = match std::fs::File::create(dir.join("runtime.log")) {
        Ok(f) => f,
        Err(e) => {
            out.error = Some(format!("runtime.log: {e}"));
            return out;
        }
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(place)
        .args(&args)
        .stdin(std::process::Stdio::null());
    match log.try_clone() {
        Ok(l2) => {
            cmd.stdout(log).stderr(l2);
        }
        Err(_) => {
            cmd.stdout(log);
        }
    }
    for k in plan::SCRUB_ENV {
        cmd.env_remove(k);
    }
    cmd.envs(env);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let _ = std::fs::write(
        dir.join("command.json"),
        serde_json::to_string_pretty(&out.command).unwrap_or_default(),
    );
    let start = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            out.error = Some(format!("can't start {}: {e}", exe.display()));
            return out;
        }
    };
    let limit = Duration::from_secs_f64(ph.timeout_s.max(1.0));
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if start.elapsed() >= limit => {
                kill_tree(&mut child);
                let _ = child.wait();
                out.timed_out = true;
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => {
                out.error = Some(format!("waiting for rustudio: {e}"));
                kill_tree(&mut child);
                let _ = child.wait();
                break None;
            }
        }
    };
    out.wall_ms = start.elapsed().as_millis();
    out.exit_code = status.and_then(|s| s.code());
    out.result = std::fs::read_to_string(dir.join("result.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    if out.timed_out {
        out.error = Some(format!(
            "timed out after {:.0}s (timeout = {})",
            ph.timeout_s, ph.timeout_s
        ));
    } else if out.result.is_none() && out.error.is_none() {
        out.error = Some(format!(
            "rustudio ended (exit {}) without a result; see {}",
            out.exit_code
                .map_or("by a signal".into(), |c| c.to_string()),
            dir.join("runtime.log").display()
        ));
    }
    if ph.profile {
        let p = dir.join("profile.rsprof");
        out.profile = rustudio_core::profiler::export::open(&p)
            .ok()
            .map(|cap| rustudio_core::profiler::report::report_json(&cap, 15, 5));
    }
    out
}

fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // SAFETY: signals the process group the child leads (process_group(0)).
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

/// Runs `work` items on up to `jobs` threads, results in input order.
pub fn pool<T: Send + Sync, R: Send>(
    items: Vec<T>,
    jobs: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let jobs = jobs.clamp(1, items.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let r = work(item);
                    results.lock().unwrap()[i] = Some(r);
                }
            });
        }
    });
    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("every item ran"))
        .collect()
}

/// Default parallel instances: half the cores, at most 4 (each CPU-only
/// instance runs its server and clients on a few threads).
pub fn default_jobs() -> usize {
    if let Some(n) = std::env::var("RUSTUDIO_SCENARIO_JOBS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
    {
        return n;
    }
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    (cores / 2).clamp(1, 4)
}
