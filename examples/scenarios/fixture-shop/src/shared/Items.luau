--!strict
-- The fixture shop's catalog and limits (shared by server and client).
local Items = {}

Items.catalog = {
	Sword = { price = 50 },
	Shield = { price = 120 },
	Potion = { price = 10 },
}

Items.maxSlots = 5
Items.startingCoins = 25

return Items
