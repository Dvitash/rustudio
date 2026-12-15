-- Initial state from the scenario's args (players, coins, inventory,
-- tutorialDone), applied to each player's loaded profile.
local Players = game:GetService("Players")
local args = Scenario.args
local want = args.players or 1

Scenario.waitFor(function()
	return #Players:GetPlayers() >= want
end, 15)

for n = 1, want do
	local p = Scenario.player(n)
	local loaded = Scenario.waitFor(function()
		return _G.FixtureShop and _G.FixtureShop.profile(p)
	end, 15)
	Scenario.check("player" .. n .. " profile loaded", loaded ~= nil)
	local fields = {}
	for _, k in ipairs({ "coins", "inventory", "tutorialDone" }) do
		if args[k] ~= nil then
			fields[k] = args[k]
		end
	end
	if next(fields) then
		_G.FixtureShop.set(p, fields)
	end
	Scenario.record("player" .. n, {
		coins = p:GetAttribute("Coins"),
		visits = p:GetAttribute("Visits"),
		roll = p:GetAttribute("WelcomeRoll"),
	})
end
Scenario.record("ready", true)
