-- Buying: every refusal has a reason the client shows.
local Items = require(game:GetService("ReplicatedStorage").Shared.Items)

local Shop = {}

function Shop.buy(profile, itemName)
	if not profile then
		return false, "not_loaded"
	end
	local item = Items.catalog[itemName]
	if not item then
		return false, "unknown_item"
	end
	if #profile.inventory >= Items.maxSlots then
		return false, "inventory_full"
	end
	if profile.coins < item.price then
		return false, "insufficient_currency"
	end
	profile.coins -= item.price
	table.insert(profile.inventory, itemName)
	return true, "ok"
end

-- The profile as attributes and leaderstats (what clients see).
function Shop.sync(player, profile)
	player:SetAttribute("Coins", profile.coins)
	player:SetAttribute("Inventory", table.concat(profile.inventory, ","))
	player:SetAttribute("TutorialDone", profile.tutorialDone)
	player:SetAttribute("Visits", profile.visits)
	player:SetAttribute("WelcomeRoll", profile.welcomeRoll)
	local stats = player:FindFirstChild("leaderstats")
	if not stats then
		stats = Instance.new("Folder")
		stats.Name = "leaderstats"
		local coins = Instance.new("IntValue")
		coins.Name = "Coins"
		coins.Parent = stats
		stats.Parent = player
	end
	stats.Coins.Value = profile.coins
end

return Shop
