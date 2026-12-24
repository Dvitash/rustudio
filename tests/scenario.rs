//! `rustudio scenario`: the library, composition, plans, judging and the
//! determinism fingerprint, on the fixture game in examples/scenarios and
//! on synthetic session results.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::time::Instant;

use rustudio::scenario::cli;
use rustudio::scenario::def::Library;
use rustudio::scenario::plan::{self, Overrides};
use rustudio::scenario::report::{self, Record};
use rustudio::scenario::run::PhaseRun;
use serde_json::{Value as J, json};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/scenarios/fixture-shop")
}

fn fixture_lib() -> Library {
    Library::discover(&[fixture().join("scenarios")], &fixture())
}

/// A fresh folder of scenario files (name → TOML).
fn temp_lib(tag: &str, files: &[(&str, &str)]) -> (PathBuf, Library) {
    let dir = std::env::temp_dir().join(format!(
        "rustudio-scenario-test-{}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let root = dir.join("scenarios");
    for (name, text) in files {
        let f = root.join(format!("{name}.toml"));
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }
    std::fs::write(dir.join("place.rbxl"), b"not opened by these tests").unwrap();
    let lib = Library::discover(&[root], &dir);
    (dir, lib)
}

fn rec(t: f64, s: &str, k: &str, body: J) -> Record {
    Record {
        t,
        s: s.into(),
        k: k.into(),
        body,
    }
}

fn result_with(lines: &[J]) -> J {
    let output: Vec<J> = lines
        .iter()
        .map(|l| json!({"level": "info", "text": format!("[scenario] {l}")}))
        .collect();
    json!({"ended": "seconds", "exit_code": 0, "errors": 0, "warnings": 0, "seconds": 6.0, "output": output,
           "frames": {"count": 360, "p99_ms": 4.0}})
}

fn phase_run(dir: &Path, result: Option<J>) -> PhaseRun {
    PhaseRun {
        dir: dir.to_path_buf(),
        result,
        exit_code: Some(0),
        timed_out: false,
        wall_ms: 10,
        command: Vec::new(),
        profile: None,
        error: None,
    }
}

#[test]
fn decorated_output_preserves_json_strings_and_rejects_missing_evidence() {
    let result = json!({"output": [
        {"text": "[Server] [scenario] {\"s\":\"server\",\"k\":\"value\",\"t\":2,\"key\":\"result\",\"v\":\"}  —  harness:88\"}  —  harness:103"},
        {"text": "[Client] [scenario] {\"s\":\"client1\",\"k\":\"state\",\"t\":2.033,\"new\":\"Jumping\"}  —  harness:103"},
        {"text": "[scenario] {\"s\":\"server\"}  —  harness:103"},
        {"text": "[scenario] {\"s\":\"server\",\"k\":\"value\",\"t\":2}junk"}
    ]});
    let events = report::records(&result);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].body["v"], "}  —  harness:88");
    assert_eq!(events[1].body["new"], "Jumping");

    let (dir, lib) = temp_lib(
        "empty-proof",
        &[(
            "smoke",
            "place = \"../place.rbxl\"\nknown_failure = \"game issue\"\n",
        )],
    );
    let plan = plan::build(
        &lib.load("smoke").unwrap(),
        &lib.roots,
        &Overrides::default(),
    )
    .unwrap();
    let run = phase_run(&dir, Some(result_with(&[])));
    let (report, _) = cli::report_run(&plan, 1, &dir, &[run], None, Instant::now(), None);
    assert_eq!(report.status, "error");
    assert!(!report.passed());
    assert!(report.phases[0].expectations.iter().any(|e| !e.ok));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_fixture_library_lists_the_named_scenarios() {
    let lib = fixture_lib();
    let entries = lib.entries();
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    for want in [
        "inventory/full",
        "shop/insufficient-currency",
        "tutorial/returning-player",
        "multiplayer/reconnect",
    ] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
    let base = entries
        .iter()
        .find(|e| e.name == "base/one-player")
        .unwrap();
    assert!(base.is_abstract);
    // patterns never pick a base, so `base/*` names nothing runnable
    assert!(lib.select(&["base/*".into()]).is_err());
    assert_eq!(
        lib.select(&["shop/*".into()]).unwrap(),
        vec!["shop/buy-sword", "shop/insufficient-currency"]
    );
    let persisted = lib.select(&["tag:persistence".into()]).unwrap();
    assert!(
        persisted.contains(&"tutorial/returning-player".to_string())
            && persisted.contains(&"multiplayer/reconnect".to_string())
    );
    let err = lib.select(&["shop/insufficient".into()]).unwrap_err();
    assert!(
        err.contains("did you mean") && err.contains("shop/insufficient-currency"),
        "{err}"
    );
}

#[test]
fn returning_player_plays_its_first_visit_first_with_shared_saves() {
    let lib = fixture_lib();
    let s = lib.load("tutorial/returning-player").unwrap();
    assert_eq!(
        s.before.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(),
        vec!["tutorial/first-visit"]
    );
    // the base's setup step and args came through `extends`
    assert!(
        s.def
            .step
            .iter()
            .any(|st| st.name.as_deref() == Some("setup"))
    );
    assert_eq!(s.def.args.get("players"), Some(&json!(1)));
    assert!(
        !s.is_abstract(),
        "abstract doesn't pass from a base to its children"
    );

    let p = plan::build(&s, &lib.roots, &Overrides::default()).unwrap();
    assert_eq!(p.place.kind, "project");
    assert!(
        p.place
            .source
            .ends_with("fixture-shop/default.project.json")
    );
    assert_eq!(p.phases.len(), 2);
    assert_eq!(p.phases[0].name, "tutorial/first-visit");
    let tmp =
        std::env::temp_dir().join(format!("rustudio-scenario-test-{}-cmd", std::process::id()));
    let store = tmp.join("datastore");
    let envs: Vec<Vec<(String, String)>> = p
        .phases
        .iter()
        .map(|ph| ph.command(&tmp.join(&ph.name), &store).unwrap().1)
        .collect();
    let dir_of = |env: &[(String, String)]| {
        env.iter()
            .find(|(k, _)| k == "RUSTUDIO_LOCAL_DATASTORE_DIR")
            .map(|(_, v)| v.clone())
    };
    assert_eq!(
        dir_of(&envs[0]),
        dir_of(&envs[1]),
        "the sessions must share their saves"
    );
    let _ = std::fs::remove_dir_all(tmp);
}

#[test]
fn reconnect_runs_two_clients_deterministically_on_the_cpu() {
    let lib = fixture_lib();
    let s = lib.load("multiplayer/reconnect").unwrap();
    let p = plan::build(&s, &lib.roots, &Overrides::default()).unwrap();
    let last = p.phases.last().unwrap();
    assert_eq!(last.clients, 2);
    let tmp = std::env::temp_dir().join(format!(
        "rustudio-scenario-test-{}-reconnect",
        std::process::id()
    ));
    let (args, env) = last.command(&tmp, &tmp.join("ds")).unwrap();
    let has = |a: &str, b: &str| args.windows(2).any(|w| w[0] == a && w[1] == b);
    assert!(
        has("--clients", "2") && has("--fixed-dt", "1/60") && has("--seed", "1"),
        "{args:?}"
    );
    assert!(args.contains(&"--no-render".to_string()) && !args.contains(&"--headless".to_string()));
    assert!(
        env.iter()
            .any(|(k, v)| k == "RUSTUDIO_DETERMINISTIC" && v == "1")
    );
    // the runtime goes first on every side, and the client-2 step goes to client 2
    let sides: Vec<&str> = last
        .luau
        .iter()
        .filter(|l| l.name == "scenario-runtime")
        .map(|l| l.side.as_str())
        .collect();
    assert_eq!(sides, vec!["server", "client:1", "client:2"]);
    assert!(
        last.luau
            .iter()
            .any(|l| l.name == "client 2 sees its coins" && l.side == "client:2")
    );
    let luau_args: Vec<&String> = args.iter().skip_while(|a| *a != "--luau").collect();
    assert_eq!(
        luau_args[1], "server",
        "the server runtime is the first --luau"
    );
    let _ = std::fs::remove_dir_all(tmp);
}

#[test]
fn command_line_overrides_reach_the_plan() {
    let lib = fixture_lib();
    let s = lib.load("inventory/full").unwrap();
    let mut o = Overrides {
        seed: Some(42),
        shots: vec![1.5],
        ..Default::default()
    };
    o.set.insert("coins".into(), json!(7));
    let p = plan::build(&s, &lib.roots, &o).unwrap();
    let ph = &p.phases[0];
    assert_eq!(ph.seed, Some(42));
    assert_eq!(ph.args["coins"], json!(7));
    assert_eq!(
        ph.args["inventory"].as_array().unwrap().len(),
        5,
        "--set keeps the other args"
    );
    assert!(ph.render, "a --shot needs pictures");
    // a shot ends the run, so the session's end is a shot too
    assert_eq!(ph.shot_times(), vec![1.5, ph.seconds]);
    let tmp = std::env::temp_dir().join(format!(
        "rustudio-scenario-test-{}-shots",
        std::process::id()
    ));
    let (args, _) = ph.command(&tmp, &tmp.join("ds")).unwrap();
    assert!(args.contains(&"--headless".to_string()));
    assert!(
        args.windows(2)
            .any(|w| w[0] == "--shots" && w[1] == format!("1.5,{}", ph.seconds))
    );
    let _ = std::fs::remove_dir_all(tmp);
}

#[test]
fn composition_cycles_and_bad_definitions_are_refused() {
    let (dir, lib) = temp_lib(
        "bad",
        &[
            ("a", "extends = [\"b\"]\nplace = \"../place.rbxl\"\n"),
            ("b", "extends = [\"a\"]\n"),
            ("typo", "place = \"../place.rbxl\"\nsecnds = 3\n"),
            (
                "two-subjects",
                "place = \"../place.rbxl\"\n[[expect]]\nvalue = \"x\"\ncheck = \"y\"\nequals = 1\n",
            ),
            (
                "no-input",
                "place = \"../place.rbxl\"\n[[expect]]\ninput = \"jump\"\noutcome = \"game\"\n",
            ),
            (
                "two-actions",
                "place = \"../place.rbxl\"\n[[input]]\nat = 1\nkey = \"Space\"\nclick = [1, 2]\n",
            ),
            (
                "bad-client",
                "place = \"../place.rbxl\"\n[[step]]\nside = \"client:3\"\ncode = \"print(1)\"\n",
            ),
            ("pre", "place = \"../place.rbxl\"\nabstract = true\n"),
            (
                "has-before",
                "place = \"../place.rbxl\"\nbefore = [\"pre\"]\n",
            ),
            ("extends-before", "extends = [\"has-before\"]\n"),
        ],
    );
    let cycle = lib.load("a").unwrap_err();
    assert!(
        cycle.contains("cycle") && cycle.contains("a -> b -> a"),
        "{cycle}"
    );
    assert!(lib.load("typo").unwrap_err().contains("secnds"));
    assert!(lib.load("two-subjects").unwrap_err().contains("2 subjects"));
    assert!(lib.load("no-input").unwrap_err().contains("no [[input]]"));
    assert!(lib.load("two-actions").unwrap_err().contains("one action"));
    assert!(lib.load("bad-client").unwrap_err().contains("client:3"));
    assert!(lib.load("extends-before").unwrap_err().contains("before"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn inputs_are_traced_to_the_game_a_gui_or_nowhere() {
    let lib = fixture_lib();
    let s = lib.load("input/textbox-eats-jump").unwrap();
    let inputs = &s.def.input;
    // open-shop (B @1.5), focus-promo (click @2.5), jump (Space @3.5)
    let recs = vec![
        rec(
            1.517,
            "client1",
            "input",
            json!({"phase": "began", "type": "Keyboard", "key": "B", "gp": false, "menu": false}),
        ),
        rec(
            2.517,
            "client1",
            "input",
            json!({"phase": "began", "type": "MouseButton1", "gp": true, "gui": "HUD.Shop.PromoCode", "menu": false}),
        ),
        rec(
            3.517,
            "client1",
            "input",
            json!({"phase": "began", "type": "Keyboard", "key": "Space", "gp": true, "focus": "HUD.Shop.PromoCode", "menu": false}),
        ),
        // a jump on another client is not client 1's
        rec(
            3.517,
            "client2",
            "state",
            json!({"old": "Running", "new": "Jumping"}),
        ),
    ];
    let d = report::diagnose_inputs(inputs, &recs);
    let by = |n: &str| d.iter().find(|x| x.name == n).unwrap();
    assert_eq!(by("open-shop").outcome, "game");
    assert_eq!(by("focus-promo").outcome, "gui");
    assert!(
        by("focus-promo")
            .culprit
            .as_deref()
            .unwrap()
            .contains("PromoCode")
    );
    let jump = by("jump");
    assert_eq!(jump.outcome, "gui");
    assert!(
        jump.culprit
            .as_deref()
            .unwrap()
            .starts_with("TextBox HUD.Shop.PromoCode")
    );
    assert!(jump.states_after.is_empty());

    // the same Space press, never seen: dropped; one record is never matched twice
    let only_b = vec![recs[0].clone()];
    let d = report::diagnose_inputs(inputs, &only_b);
    assert_eq!(
        d.iter().map(|x| x.outcome.as_str()).collect::<Vec<_>>(),
        vec!["game", "dropped", "dropped"]
    );
    let twice = vec![inputs[0].clone(), inputs[0].clone()];
    let d = report::diagnose_inputs(&twice, &only_b);
    assert_eq!(d[1].outcome, "dropped");
}

#[test]
fn values_probes_and_inputs_are_judged() {
    let lib = fixture_lib();
    let s = lib.load("movement/jump").unwrap();
    let p = plan::build(&s, &lib.roots, &Overrides::default()).unwrap();
    let ph = &p.phases[0];
    let body = |t: f64, y: f64| json!({"k": "probe", "t": t, "s": "client1", "name": "body", "kind": "physics", "v": {"@character": {"pos": {"x": 0, "y": y, "z": 0}}}});
    let mut lines = vec![json!({"k": "value", "t": 0.6, "s": "server", "key": "ready", "v": true})];
    lines.extend([(1.5, 3.0), (2.1, 6.4), (2.4, 10.9), (3.0, 3.01)].map(|(t, y)| body(t, y)));
    lines.push(json!({"k": "input", "t": 2.017, "s": "client1", "phase": "began", "type": "Keyboard", "key": "Space", "gp": false}));
    lines.push(
        json!({"k": "state", "t": 2.033, "s": "client1", "old": "Running", "new": "Jumping"}),
    );
    let result = result_with(&lines);
    let recs = report::records(&result);
    assert_eq!(recs.len(), lines.len());
    let run = phase_run(Path::new("/nonexistent"), Some(result.clone()));
    let inputs = report::diagnose_inputs(&ph.inputs, &recs);
    let judged = report::judge(ph, &run, &recs, &inputs);
    assert!(judged.iter().all(|j| j.ok), "{judged:#?}");
    let apex = judged.iter().find(|j| j.expect == "jump apex").unwrap();
    assert_eq!(apex.actual, json!(10.9));

    // no landing: the last sample is still in the air
    let mut lines2 = lines.clone();
    lines2[4] = body(3.0, 8.0);
    let r2 = result_with(&lines2);
    let recs2 = report::records(&r2);
    let j2 = report::judge(
        ph,
        &phase_run(Path::new("/x"), Some(r2.clone())),
        &recs2,
        &inputs,
    );
    assert!(!j2.iter().find(|j| j.expect == "landed").unwrap().ok);

    // an error line and a failed Luau check fail the session on their own
    let mut r3 = result.clone();
    r3["errors"] = json!(1);
    r3["output"]
        .as_array_mut()
        .unwrap()
        .push(json!({"level": "error", "text": "Workspace.Script:3: boom"}));
    r3["output"].as_array_mut().unwrap().push(json!({"level": "info", "text": "[scenario] {\"k\":\"check\",\"t\":1,\"s\":\"server\",\"name\":\"x\",\"ok\":false}"}));
    let recs3 = report::records(&r3);
    let j3 = report::judge(
        ph,
        &phase_run(Path::new("/x"), Some(r3.clone())),
        &recs3,
        &inputs,
    );
    let failed: Vec<&str> = j3
        .iter()
        .filter(|j| !j.ok)
        .map(|j| j.expect.as_str())
        .collect();
    assert_eq!(failed.len(), 2, "{failed:?}");
    assert!(
        j3.iter()
            .any(|j| !j.ok && j.note.as_deref().is_some_and(|n| n.contains("boom")))
    );

    // no result at all: one failure saying why
    let j4 = report::judge(ph, &phase_run(Path::new("/x"), None), &[], &inputs);
    assert_eq!(j4.len(), 1);
    assert!(!j4[0].ok);
}

#[test]
fn known_failures_and_statuses() {
    let (dir, lib) = temp_lib(
        "known",
        &[(
            "flaky/shop",
            "place = \"../../place.rbxl\"\nknown_failure = \"issue 12: refunds\"\n[[expect]]\nvalue = \"refund\"\nequals = 10\n",
        )],
    );
    let s = lib.load("flaky/shop").unwrap();
    let p = plan::build(&s, &lib.roots, &Overrides::default()).unwrap();
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let place = dir.join("place.rbxl");
    let fail =
        result_with(&[json!({"k": "value", "t": 1, "s": "server", "key": "refund", "v": 0})]);
    let (rep, replay) = cli::report_run(
        &p,
        1,
        &out,
        &[phase_run(&out, Some(fail))],
        Some(&place),
        Instant::now(),
        None,
    );
    assert_eq!(rep.status, "known_failure");
    assert!(rep.passed());
    assert!(out.join("report.json").is_file() && out.join("replay.json").is_file());
    assert_eq!(replay.unwrap().plan.name, "flaky/shop");

    let pass =
        result_with(&[json!({"k": "value", "t": 1, "s": "server", "key": "refund", "v": 10})]);
    let (rep, _) = cli::report_run(
        &p,
        1,
        &out,
        &[phase_run(&out, Some(pass))],
        Some(&place),
        Instant::now(),
        None,
    );
    assert_eq!(rep.status, "unexpected_pass");
    assert!(!rep.passed(), "a fixed known failure must be noticed");

    let (rep, _) = cli::report_run(
        &p,
        1,
        &out,
        &[phase_run(&out, None)],
        Some(&place),
        Instant::now(),
        None,
    );
    assert_eq!(rep.status, "error");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn fingerprints_ignore_float_noise_and_notes_but_not_changes() {
    let a = vec![
        rec(1.0, "server", "value", json!({"key": "coins", "v": 25})),
        rec(
            1.5,
            "client1",
            "probe",
            json!({"name": "body", "kind": "physics", "v": {"y": 3.0001}}),
        ),
        rec(1.6, "server", "note", json!({"text": "took 3ms"})),
    ];
    let mut b = a.clone();
    b[1].body["v"]["y"] = json!(3.0002);
    b[2].body["text"] = json!("took 9ms");
    let fa = report::canonical(&a, rustudio::scenario::def::Timing::Fixed);
    let fb = report::canonical(&b, rustudio::scenario::def::Timing::Fixed);
    assert_eq!(report::fingerprint(&fa), report::fingerprint(&fb));

    let mut c = a.clone();
    c[0].body["v"] = json!(26);
    let fc = report::canonical(&c, rustudio::scenario::def::Timing::Fixed);
    assert_ne!(report::fingerprint(&fa), report::fingerprint(&fc));
    let (i, x, y) = report::first_difference(&fa, &fc).unwrap();
    assert!(
        x.unwrap().contains("25") && y.unwrap().contains("26"),
        "line {i}"
    );

    // real time: the same events at other times are the same run
    let mut d = a.clone();
    d[0].t = 1.2;
    assert_ne!(
        report::canonical(&a, rustudio::scenario::def::Timing::Fixed),
        report::canonical(&d, rustudio::scenario::def::Timing::Fixed)
    );
    assert_eq!(
        report::canonical(&a, rustudio::scenario::def::Timing::Realtime),
        report::canonical(&d, rustudio::scenario::def::Timing::Realtime)
    );
}

#[test]
fn fields_reach_into_keys_with_dots_and_arrays() {
    let v = json!({"Workspace.Ball": {"pos": {"y": 4}}, "list": [{"name": "a"}, {"name": "b"}]});
    assert_eq!(report::field(&v, "Workspace.Ball.pos.y"), Some(&json!(4)));
    assert_eq!(report::field(&v, "list.2.name"), Some(&json!("b")));
    assert_eq!(
        report::field(&v, "list.0.name"),
        None,
        "arrays count from 1, as in Luau"
    );
}

/// Sounds under --fixed-dt load on the same frame in every run, the ones that
/// can't be had included. Nothing listens at the proxy, so no request leaves
/// this machine. Needs a built rustudio, as the test below.
#[test]
#[ignore]
fn missing_sounds_repeat_exactly() {
    let dir = std::env::temp_dir().join(format!("rustudio-sounds-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let first = 7_000_000_500u64;
    let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data".to_vec();
    wav.extend(8000u32.to_le_bytes());
    wav.resize(wav.len() + 8000, 0);
    let riff = (wav.len() as u32 - 8).to_le_bytes();
    wav[4..8].copy_from_slice(&riff);
    let sounds: String = (0..40)
        .map(|i| {
            format!(
                r#"<Item class="Sound" referent="S{i}"><Properties><string name="Name">s{i:02}</string><Content name="SoundId"><url>rbxassetid://{}</url></Content></Properties></Item>"#,
                first + i
            )
        })
        .collect();
    let script = r#"
local sounds = game:GetService("SoundService"):GetChildren()
table.sort(sounds, function(a, b) return a.Name < b.Name end)
local frame = 0
game:GetService("RunService").Heartbeat:Connect(function()
    frame += 1
    if frame > 30 then return end
    local row = {}
    for i, s in sounds do row[i] = if s.IsLoaded then "1" else "0" end
    print("[sounds]", frame, table.concat(row))
end)"#;
    let place = format!(
        r#"<roblox version="4"><Item class="SoundService" referent="A"><Properties><string name="Name">SoundService</string></Properties>{sounds}</Item><Item class="ServerScriptService" referent="B"><Properties><string name="Name">ServerScriptService</string></Properties><Item class="Script" referent="C"><Properties><string name="Name">watch</string><ProtectedString name="Source"><![CDATA[{script}]]></ProtectedString></Properties></Item></Item></roblox>"#
    );
    let run = |n: usize| -> Vec<String> {
        let dir = dir.join(n.to_string());
        let cache = dir.join("cache");
        std::fs::create_dir_all(cache.join("assets")).unwrap();
        // Every fourth sound is on disk.
        for i in (0..40).step_by(4) {
            std::fs::write(cache.join("assets").join(format!("{}_vlatest.bin", first + i)), &wav).unwrap();
        }
        std::fs::write(dir.join("place.rbxlx"), &place).unwrap();
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_rustudio"));
        for k in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY", "all_proxy", "https_proxy", "http_proxy"] {
            c.env(k, "http://127.0.0.1:9");
        }
        let o = c
            .env("RUSTUDIO_CACHE_DIR", &cache)
            .env("RUSTUDIO_MCP", "0")
            .env("RUSTUDIO_NO_UPDATE_CHECK", "1")
            .env_remove("RUSTUDIO_OFFLINE")
            .arg(dir.join("place.rbxlx"))
            .args(["--no-ui", "--no-render", "--play", "--from-play", "--clients", "1"])
            .args(["--fixed-dt", "1/60", "--seed", "1", "--seconds", "1", "--result"])
            .arg(dir.join("result.json"))
            .output()
            .unwrap();
        let text = std::fs::read_to_string(dir.join("result.json"))
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&o.stderr)));
        let v: J = serde_json::from_str(&text).unwrap();
        v["output"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|l| l["text"].as_str())
            .filter(|t| t.contains("[sounds]"))
            .map(str::to_string)
            .collect()
    };
    let (a, b) = (run(1), run(2));
    assert!(a.len() >= 30, "{a:?}");
    assert!(a.last().unwrap().contains(&"1000".repeat(10)), "{a:?}");
    assert_eq!(a, b);
    let _ = std::fs::remove_dir_all(dir);
}

/// Runs the fixture for real, twice, and checks both runs match. Needs a
/// built rustudio that can play headless: `cargo test --test scenario -- --ignored`.
#[test]
#[ignore]
fn fixture_scenarios_pass_and_repeat_exactly() {
    let out = std::env::temp_dir().join(format!("rustudio-scenario-e2e-{}", std::process::id()));
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_rustudio"))
        .current_dir(fixture())
        .args([
            "scenario",
            "verify",
            "inventory/full",
            "movement/jump",
            "--json",
            "--jobs",
            "2",
            "--out",
        ])
        .arg(&out)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&o.stdout);
    let v: J = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{e}: {text}\n{}", String::from_utf8_lossy(&o.stderr)));
    assert_eq!(v["status"], "passed", "{text}");
    for d in v["determinism"].as_array().unwrap() {
        assert_eq!(d["same"], true, "{d}");
    }
    let replay = v["scenarios"][0]["replay"].as_str().unwrap().to_string();
    let r = std::process::Command::new(env!("CARGO_BIN_EXE_rustudio"))
        .args(["scenario", "replay", &replay, "--json", "--out"])
        .arg(out.join("replay"))
        .output()
        .unwrap();
    let rv: J = serde_json::from_str(&String::from_utf8_lossy(&r.stdout)).unwrap();
    assert_eq!(rv["reproduced"], true, "{rv}");
    let _ = std::fs::remove_dir_all(out);
}
