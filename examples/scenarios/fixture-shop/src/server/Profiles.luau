-- Player saves in a DataStore (rustudio keeps them in a local file when
-- RUSTUDIO_LOCAL_DATASTORE is set, so later sessions see them).
local DataStoreService = game:GetService("DataStoreService")
local Items = require(game:GetService("ReplicatedStorage").Shared.Items)

local store = DataStoreService:GetDataStore("FixtureProfiles-v1")
local loaded = {}

local Profiles = {}

local function key(player)
	return "player_" .. player.UserId .. "_" .. player.Name
end

function Profiles.save(player)
	local profile = loaded[player]
	if not profile then
		return false
	end
	local ok, err = pcall(function()
		store:SetAsync(key(player), profile)
	end)
	if not ok then
		warn("profile save failed for " .. player.Name .. ": " .. tostring(err))
	end
	return ok
end

function Profiles.load(player)
	local ok, data = pcall(function()
		return store:GetAsync(key(player))
	end)
	if not ok then
		warn("profile load failed for " .. player.Name .. ": " .. tostring(data))
		data = nil
	end
	local profile = data
		or {
			coins = Items.startingCoins,
			inventory = {},
			tutorialDone = false,
			visits = 0,
		}
	profile.visits += 1
	loaded[player] = profile
	Profiles.save(player)
	return profile
end

function Profiles.get(player)
	return loaded[player]
end

function Profiles.release(player)
	Profiles.save(player)
	loaded[player] = nil
end

return Profiles
