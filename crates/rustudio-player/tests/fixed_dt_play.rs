//! Two-client Play on the simulated clock (`--fixed-dt 1/60`), framed as the
//! player app frames it. The clock is the process's, so these run apart from
//! the crate's unit tests, one at a time.

use std::sync::{Mutex, MutexGuard};

use rbx_dom_weak::InstanceBuilder;
use rustudio_engine::runtime::Side;
use rustudio_player::game::Game;

const DT: f64 = 1.0 / 60.0;

fn sim_clock() -> MutexGuard<'static, ()> {
    static CLOCK: Mutex<()> = Mutex::new(());
    let guard = CLOCK.lock().unwrap_or_else(|e| e.into_inner());
    rustudio_core::sim_clock::enable(DT);
    guard
}

fn tick(game: &mut Game, frames: usize) {
    let ctx = egui::Context::default();
    for _ in 0..frames {
        rustudio_core::sim_clock::advance();
        rustudio_engine::runtime::advance_sim_clock_frame(DT);
        game.play_tick(&ctx, DT as f32, &mut (), true, false);
    }
}

/// Two-client Play of a place with `server` as its one server Script and a
/// RemoteEvent, run until both players are in.
fn play(server: &str) -> Game {
    let mut game = Game::new(None);
    game.fixed_dt = Some(DT as f32);
    let root = game.doc.dom.root_ref();
    for (service, child) in [
        ("ReplicatedStorage", InstanceBuilder::new("RemoteEvent").with_name("Bus")),
        ("ServerScriptService", InstanceBuilder::new("Script").with_property("Source", server.to_string())),
    ] {
        let parent = game
            .doc
            .find_child(root, service)
            .unwrap_or_else(|| game.doc.dom.insert(root, InstanceBuilder::new(service).with_name(service)));
        game.doc.dom.insert(parent, child);
    }
    game.start_play_multi(2, &mut (), false, None);
    tick(&mut game, 20);
    game
}

/// `client`'s (None: the server's) value of a Luau expression, as text.
fn eval(game: &mut Game, client: Option<usize>, expr: &str) -> String {
    let code = format!("error('RES[' .. tostring({expr}) .. ']', 0)");
    let err = match client {
        Some(idx) => game.run_luau_client(idx, &code),
        None => game.run_luau(Side::Server, &code),
    }
    .unwrap_or_default();
    match err.split_once("RES[").and_then(|(_, rest)| rest.rsplit_once(']')) {
        Some((value, _)) => value.to_string(),
        None => err,
    }
}

fn seconds(game: &mut Game, expr: &str) -> f64 {
    let text = eval(game, None, expr);
    text.parse().unwrap_or_else(|_| panic!("{expr} = {text}"))
}

/// A joined player is Connected on the server and on every client. It joins
/// Loading and changes once, which is what scripts waiting for it listen to.
#[test]
fn joined_players_become_connected() {
    let _clock = sim_clock();
    let mut game = play(
        r#"
        game:GetService("Players").PlayerAdded:Connect(function(player)
            player:SetAttribute("Added", player.Presence.Name)
            player:GetPropertyChangedSignal("Presence"):Connect(function()
                player:SetAttribute("Changes", (player:GetAttribute("Changes") or 0) + 1)
            end)
        end)
        "#,
    );
    for name in ["Player1", "Player2"] {
        for side in [None, Some(0), Some(1)] {
            assert_eq!(
                eval(&mut game, side, &format!("game.Players.{name}.Presence == Enum.PlayerPresence.Connected")),
                "true",
                "{name} on {side:?}"
            );
        }
        assert_eq!(eval(&mut game, None, &format!("game.Players.{name}:GetAttribute('Added')")), "Loading");
        assert_eq!(eval(&mut game, None, &format!("game.Players.{name}:GetAttribute('Changes')")), "1");
        assert_eq!(
            eval(&mut game, None, &format!("pcall(function() game.Players.{name}.Presence = Enum.PlayerPresence.Loading end)")),
            "false"
        );
    }
    game.stop_play(&mut ());
}

/// os.clock moves by at least the time a wait or delay was given, and by less
/// than a frame more, wherever in a frame it was made: in PlayerAdded (which
/// runs before the frame's own time moves) after many os.clock calls, and in
/// a remote's handler.
#[test]
fn waits_and_delays_last_their_time_on_os_clock() {
    let _clock = sim_clock();
    let mut game = play(
        r#"
        local function measure(player, name, time)
            for _ = 1, 250 do
                os.clock()
            end
            local from = os.clock()
            task.delay(time, function()
                player:SetAttribute(name .. "Delay", os.clock() - from)
            end)
            task.spawn(function()
                local waitFrom = os.clock()
                task.wait(time)
                player:SetAttribute(name .. "Wait", os.clock() - waitFrom)
            end)
        end
        game:GetService("Players").PlayerAdded:Connect(function(player)
            measure(player, "Join", 30)
        end)
        game:GetService("ReplicatedStorage").Bus.OnServerEvent:Connect(function(player)
            measure(player, "Remote", 1)
        end)
        "#,
    );
    for idx in 0..2 {
        assert_eq!(game.run_luau_client(idx, "game.ReplicatedStorage.Bus:FireServer()"), None);
    }
    tick(&mut game, 1810);
    for name in ["Player1", "Player2"] {
        for (what, time) in [("JoinDelay", 30.0), ("JoinWait", 30.0), ("RemoteDelay", 1.0), ("RemoteWait", 1.0)] {
            let took = seconds(&mut game, &format!("string.format('%.17g', game.Players.{name}:GetAttribute('{what}') or -1)"));
            assert!(took >= time && took < time + DT, "{name} {what}: {took}");
        }
    }
    game.stop_play(&mut ());
}

/// A loop of frame-long waits with a little os.clock work between them runs
/// nearly every frame (each wait and its work take their time, so now and then
/// one ends a frame later), and os.clock stays on the simulated clock.
#[test]
fn frame_long_waits_do_not_make_the_clock_drift() {
    let _clock = sim_clock();
    let mut game = play(
        r#"
        task.wait(0.5)
        local from, simulated, count = os.clock(), tick(), 0
        while true do
            for _ = 1, 100 do
                os.clock()
            end
            task.wait(1 / 60)
            count += 1
            workspace:SetAttribute("Count", count)
            workspace:SetAttribute("Took", os.clock() - from)
            workspace:SetAttribute("Simulated", tick() - simulated)
        end
        "#,
    );
    tick(&mut game, 300);
    let [count, took, simulated] =
        ["Count", "Took", "Simulated"].map(|name| seconds(&mut game, &format!("workspace:GetAttribute('{name}')")));
    // (100 calls of 10 us: 0.06 of a frame)
    assert!(count > 0.9 * simulated / DT, "{count} waits in {simulated} s");
    assert!(took >= count * (DT + 0.001), "{count} waits took {took}");
    assert!((took - simulated).abs() < DT, "os.clock moved {took} in {simulated} s");
    game.stop_play(&mut ());
}
