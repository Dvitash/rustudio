-- The fixture shop's HUD: coins, a shop (B or the Shop button) with buy
-- buttons and a promo-code box, and a "press Space to jump" tutorial.
local Players = game:GetService("Players")
local ReplicatedStorage = game:GetService("ReplicatedStorage")
local UserInputService = game:GetService("UserInputService")

local player = Players.LocalPlayer
local remotes = ReplicatedStorage:WaitForChild("Remotes")

local function make(class, props, parent)
	local inst = Instance.new(class)
	for k, v in pairs(props) do
		inst[k] = v
	end
	inst.Parent = parent
	return inst
end

local gui = make("ScreenGui", { Name = "HUD", IgnoreGuiInset = true, ResetOnSpawn = false }, nil)
local coins = make("TextLabel", {
	Name = "CoinsLabel",
	Position = UDim2.fromOffset(20, 20),
	Size = UDim2.fromOffset(200, 40),
	Text = "Coins: ?",
}, gui)
local shopButton = make("TextButton", {
	Name = "ShopButton",
	Position = UDim2.fromOffset(20, 70),
	Size = UDim2.fromOffset(160, 50),
	Text = "Shop (B)",
}, gui)
local shop = make("Frame", {
	Name = "Shop",
	Position = UDim2.fromOffset(240, 70),
	Size = UDim2.fromOffset(420, 300),
	Visible = false,
}, gui)
local buySword = make("TextButton", {
	Name = "BuySword",
	Position = UDim2.fromOffset(20, 20),
	Size = UDim2.fromOffset(180, 50),
	Text = "Sword (50)",
}, shop)
local buyPotion = make("TextButton", {
	Name = "BuyPotion",
	Position = UDim2.fromOffset(220, 20),
	Size = UDim2.fromOffset(180, 50),
	Text = "Potion (10)",
}, shop)
make("TextBox", {
	Name = "PromoCode",
	Position = UDim2.fromOffset(20, 120),
	Size = UDim2.fromOffset(380, 50),
	Text = "",
	PlaceholderText = "Promo code",
	ClearTextOnFocus = false,
}, shop)
local status = make("TextLabel", {
	Name = "Status",
	Position = UDim2.fromOffset(20, 190),
	Size = UDim2.fromOffset(380, 40),
	Text = "",
}, shop)
local tutorial = make("Frame", {
	Name = "Tutorial",
	Position = UDim2.fromOffset(440, 600),
	Size = UDim2.fromOffset(400, 60),
	Visible = false,
}, gui)
make("TextLabel", {
	Name = "Hint",
	Size = UDim2.fromScale(1, 1),
	Text = "Press Space to jump",
}, tutorial)
gui.Parent = player:WaitForChild("PlayerGui")

local function refresh()
	coins.Text = "Coins: " .. tostring(player:GetAttribute("Coins") or "?")
	tutorial.Visible = player:GetAttribute("TutorialDone") == false
end
player:GetAttributeChangedSignal("Coins"):Connect(refresh)
player:GetAttributeChangedSignal("TutorialDone"):Connect(refresh)
refresh()

local function toggleShop()
	shop.Visible = not shop.Visible
end
shopButton.Activated:Connect(toggleShop)
UserInputService.InputBegan:Connect(function(input, processed)
	if processed then
		return
	end
	if input.KeyCode == Enum.KeyCode.B then
		toggleShop()
	end
end)

local function buy(itemName)
	local _, reason = remotes.Buy:InvokeServer(itemName)
	status.Text = reason
end
buySword.Activated:Connect(function()
	buy("Sword")
end)
buyPotion.Activated:Connect(function()
	buy("Potion")
end)

local function watch(character)
	local humanoid = character:WaitForChild("Humanoid")
	humanoid.StateChanged:Connect(function(_, new)
		if new == Enum.HumanoidStateType.Jumping and tutorial.Visible then
			tutorial.Visible = false
			remotes.TutorialDone:FireServer()
		end
	end)
end
player.CharacterAdded:Connect(watch)
if player.Character then
	task.spawn(watch, player.Character)
end
