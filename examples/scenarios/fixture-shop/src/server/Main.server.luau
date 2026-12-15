-- The fixture shop's server: profiles, the Buy remote, the tutorial.
local Players = game:GetService("Players")
local ReplicatedStorage = game:GetService("ReplicatedStorage")

local Profiles = require(script.Parent.Profiles)
local Shop = require(script.Parent.Shop)

local remotes = Instance.new("Folder")
remotes.Name = "Remotes"
local buy = Instance.new("RemoteFunction")
buy.Name = "Buy"
buy.Parent = remotes
local tutorialDone = Instance.new("RemoteEvent")
tutorialDone.Name = "TutorialDone"
tutorialDone.Parent = remotes
remotes.Parent = ReplicatedStorage

local function purchase(player, itemName)
	local profile = Profiles.get(player)
	local ok, reason = Shop.buy(profile, itemName)
	if ok then
		Profiles.save(player)
	end
	if profile then
		Shop.sync(player, profile)
	end
	return ok, reason
end

buy.OnServerInvoke = function(player, itemName)
	if typeof(itemName) ~= "string" then
		return false, "unknown_item"
	end
	return purchase(player, itemName)
end

tutorialDone.OnServerEvent:Connect(function(player)
	local profile = Profiles.get(player)
	if profile and not profile.tutorialDone then
		profile.tutorialDone = true
		Profiles.save(player)
		Shop.sync(player, profile)
	end
end)

local function onPlayer(player)
	local profile = Profiles.load(player)
	-- A roll on unseeded math.random: rustudio --seed makes it repeat.
	profile.welcomeRoll = math.random(1, 100)
	Shop.sync(player, profile)
end

Players.PlayerAdded:Connect(onPlayer)
for _, p in ipairs(Players:GetPlayers()) do
	task.spawn(onPlayer, p)
end
Players.PlayerRemoving:Connect(Profiles.release)
game:BindToClose(function()
	for _, p in ipairs(Players:GetPlayers()) do
		Profiles.save(p)
	end
end)

-- For scenario steps (harness Luau shares _G with the game's scripts).
_G.FixtureShop = {
	profile = Profiles.get,
	buy = purchase,
	set = function(player, fields)
		local profile = Profiles.get(player)
		if not profile then
			return false
		end
		for k, v in pairs(fields) do
			profile[k] = v
		end
		Profiles.save(player)
		Shop.sync(player, profile)
		return true
	end,
}
